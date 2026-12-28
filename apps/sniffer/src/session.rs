//! A single capture window. No remote work runs while the scanner is active.

use std::{
    collections::BTreeMap,
    fs,
    io::{self, IsTerminal, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

use serde_json::{Value, json};

use crate::{
    args::Args,
    capture::{self, Options},
    error::{Error, Result},
    upload::{Batch, Client, Record, Sink, SupabaseConfig},
};

/// Lot positions in the sniffer payload.
const SIZES: [u64; 4] = [1, 10, 100, 1000];

/// Run a single check, manual entry or scan using the existing config.
pub(crate) async fn run(args: &Args, options: Options, config: &SupabaseConfig) -> Result<()> {
    if !config.url.starts_with("https://") {
        return Err(Error::Config(
            "Set [supabase] url to an HTTPS project".into(),
        ));
    }
    let client = Client::new(&config.url, &config.key()?);
    if let [item, lot, total] = args.manual.as_slice() {
        if *item == 0 || !SIZES.contains(lot) || *total == 0 {
            return Err(Error::Config(
                "Expected ITEM LOT TOTAL with a positive price".into(),
            ));
        }
        let body = json!({"item": item, "size": lot, "total": total});
        return tokio::task::spawn_blocking(move || {
            client.rpc("manual_price", &body).map_err(Error::Config)?;
            eprintln!("Saved manual price (unverified)");
            Ok(())
        })
        .await?;
    }
    if let Some(item) = args.verify {
        return tokio::task::spawn_blocking(move || {
            let rows = check(&client, u64::from(item))?;
            eprintln!("{rows}");
            Ok(())
        })
        .await?;
    }
    let output = args
        .scan_output
        .as_deref()
        .ok_or_else(|| Error::Config("Missing output".into()))?;
    if options.read.is_some() {
        return Err(Error::Config("Sessions require live capture".into()));
    }
    let (batch, status) = collect(options, output, args.window_id).await?;
    tokio::task::spawn_blocking(move || {
        finish(&batch, status, |batch, partial| {
            sync(&client, batch, partial)
        })
    })
    .await?
}

/// Report the scanner failure even when recovery succeeds. Never retry a submission here.
fn finish(
    batch: &Batch,
    status: std::process::ExitStatus,
    upload: impl FnOnce(&Batch, bool) -> Result<()>,
) -> Result<()> {
    let partial = !status.success();
    if partial {
        eprintln!("Scanner stopped ({status}). Saving and syncing partial scan.");
    }
    upload(batch, partial)?;
    if partial {
        return Err(Error::Scan("Partial scan synced. Close any open chart and run hdv-session --resume with the same filters.".into()));
    }
    Ok(())
}

/// Start the scanner only when libpcap is listening. Drain even after a scanner failure.
async fn collect(
    mut options: Options,
    output: &str,
    window_id: Option<u64>,
) -> Result<(Batch, std::process::ExitStatus)> {
    let (sender, records) = mpsc::channel();
    let (ready, listening) = mpsc::channel();
    options.records = Some(sender);
    options.ready = Some(ready);
    let stop = Arc::new(AtomicBool::new(false));
    let mut capture = tokio::spawn(capture::run(options, Arc::clone(&stop)));
    let scan = async {
        tokio::task::spawn_blocking(move || listening.recv())
            .await?
            .map_err(|_| Error::Config("Capture did not start".into()))?;
        let mut scanner = tokio::process::Command::new("hdv-scan");
        if let Some(id) = window_id {
            scanner.arg("--window-id").arg(id.to_string());
        }
        let status = scanner
            .args(["--output", output, "--scan-item", "--top", "-v"])
            .kill_on_drop(true)
            .status()
            .await?;
        // Let the final response reach the capture loop before closing its channel.
        tokio::time::sleep(Duration::from_millis(500)).await;
        Ok::<_, Error>(status)
    };
    let outcome = tokio::select! {
        biased;
        _ = tokio::signal::ctrl_c() => Err(Error::Scan("Scan cancelled, no sync".into())),
        result = scan => result,
        result = &mut capture => {
            result??;
            return Err(Error::Config("Capture stopped before scan completion".into()));
        }
    };
    stop.store(true, Ordering::Relaxed);
    capture.await??;
    let status = outcome?;
    Ok((compact(records)?, status))
}

/// Retain the final observation per item, including unavailable lots.
fn compact(records: impl IntoIterator<Item = Record>) -> Result<Batch> {
    let mut latest = BTreeMap::new();
    let mut batch = Batch::default();
    for record in records {
        if let Record::Lot(lot) = record {
            latest.insert(lot.item, lot);
        } else {
            batch.push(record);
        }
    }
    if latest.is_empty() {
        return Err(Error::Config("No prices captured, no sync".into()));
    }
    batch.lots = latest.into_values().collect();
    Ok(batch)
}

/// Read all four lots and save their original timestamps via the database.
fn check(client: &Client, item: u64) -> Result<Value> {
    let mut history = client.history(item).map_err(Error::Config)?;
    let rows = history["current"]
        .as_array()
        .ok_or_else(|| Error::Config("Missing current lots".into()))?;
    let mut seen = Vec::new();
    for row in rows {
        let size = row["lot_size"].as_u64().unwrap_or_default();
        if !SIZES.contains(&size) || seen.contains(&size) || row["price"].as_u64().is_none() {
            return Err(Error::Config("Invalid Astrub lot".into()));
        }
        seen.push(size);
    }
    client
        .rpc("cache_prices", &json!({"item":item,"prices":rows}))
        .map_err(Error::Config)?;
    Ok(history["current"].take())
}

/// Compare total prices without rounding unit prices or inventing missing offers.
fn differences(batch: &Batch, remote: &BTreeMap<u64, Value>) -> Vec<Value> {
    let mut changes = Vec::new();
    for lot in &batch.lots {
        let Some(rows) = remote.get(&lot.item).and_then(Value::as_array) else {
            continue;
        };
        for (size, &price) in SIZES.into_iter().zip(&lot.prices) {
            if price > 0
                && !rows
                    .iter()
                    .any(|r| r["lot_size"] == size && r["price"] == price)
            {
                changes.push(json!({"server_id":3,"item_id":lot.item,"lot_size":size,
                    "price":price,"observed_ms":lot.at}));
            }
        }
    }
    changes
}

/// Translate a saved lot total into a market-view observation. Never replay old scans.
fn observation(change: &Value, device: &str, event: &str, now: i64) -> Result<Value> {
    let at = change["observed_ms"].as_i64().unwrap_or_default();
    if at <= 0 || !(0..3_600_000).contains(&now.saturating_sub(at)) {
        return Err(Error::Config("Observation outside the last hour".into()));
    }
    Ok(json!({
        "server_id": 3, "item_id": change["item_id"], "quantity": change["lot_size"],
        "price": change["price"], "captured_at": at / 1000, "source": "companion_market_view",
        "transaction_confirmed": true, "device_id": device, "event_id": event
    }))
}

/// Verify totals only against the fresh response for this item.
fn matches_lot(rows: &Value, change: &Value) -> bool {
    rows.as_array().is_some_and(|lots| {
        lots.iter()
            .any(|row| row["lot_size"] == change["lot_size"] && row["price"] == change["price"])
    })
}

/// Show one transient line during a request, or one plain line in redirected logs.
#[derive(Debug)]
struct Progress {
    /// Clear the live line before warnings, errors and summaries.
    live: bool,
}

impl Progress {
    /// Report the current position, including the request about to start.
    fn show(message: std::fmt::Arguments<'_>) -> Self {
        let mut output = io::stderr().lock();
        let live = output.is_terminal();
        if live {
            let _ = write!(output, "\rAstrub {message}");
            let _ = output.flush();
        } else {
            let _ = writeln!(output, "Astrub {message}");
        }
        Self { live }
    }
}

impl Drop for Progress {
    fn drop(&mut self) {
        if self.live {
            let _ = write!(io::stderr(), "\r\x1b[2K");
        }
    }
}

/// Publish consecutive changes for one item together, then refresh its Supabase cache.
fn publish(client: &Client, changes: &[Value], device: &str) -> Result<()> {
    let mut verified = 0;
    let mut submitted = 0;
    let mut position = 0;
    for group in changes.chunk_by(|a, b| a["item_id"] == b["item_id"]) {
        let item = group[0]["item_id"]
            .as_u64()
            .filter(|id| *id > 0)
            .ok_or_else(|| Error::Config("Missing item ID".into()))?;
        let mut accepted = Vec::new();
        let mut failure = None;
        for change in group {
            position += 1;
            let event = fs::read_to_string("/proc/sys/kernel/random/uuid")?;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|e| Error::Config(e.to_string()))?;
            let Ok(body) = observation(
                change,
                device,
                event.trim(),
                i64::try_from(now.as_millis()).unwrap_or_default(),
            ) else {
                eprintln!("Skipping stale or invalid Astrub observation for {item}");
                continue;
            };
            let _progress = Progress::show(format_args!(
                "Publish [{position}/{}] item #{item} ×{} · {} K",
                changes.len(),
                change["lot_size"],
                change["price"]
            ));
            if let Err(error) = client.publish(&body) {
                failure = Some(format!(
                    "Astrub item {item} x{} failed: {error}",
                    change["lot_size"]
                ));
                break;
            }
            accepted.push(change);
            submitted += 1;
            std::thread::sleep(Duration::from_secs(1));
        }
        if !accepted.is_empty() {
            let rows = {
                let _progress = Progress::show(format_args!(
                    "Verify [{position}/{}] item #{item} · {} lots",
                    changes.len(),
                    accepted.len()
                ));
                let result = check(client, item)?;
                std::thread::sleep(Duration::from_secs(1));
                result
            };
            for change in accepted {
                if matches_lot(&rows, change) {
                    verified += 1;
                } else {
                    eprintln!(
                        "Astrub {item} x{} unverified after publication",
                        change["lot_size"]
                    );
                }
            }
        }
        if let Some(error) = failure {
            return Err(Error::Config(error));
        }
    }
    eprintln!(
        "Astrub verified {verified}/{submitted} submitted lots ({} differences)",
        changes.len()
    );
    if verified != changes.len() {
        return Err(Error::Config("Incomplete Astrub verification".into()));
    }
    Ok(())
}

/// Persist the complete or partial batch before any network call.
fn sync(client: &Client, batch: &Batch, partial: bool) -> Result<()> {
    let dir = dirs::data_dir()
        .ok_or_else(|| Error::Config("Missing data directory".into()))?
        .join("hdv/scans");
    fs::create_dir_all(&dir)?;
    let stamp = batch
        .lots
        .iter()
        .map(|lot| lot.at)
        .max()
        .unwrap_or_default();
    let (suffix, label) = if partial {
        (".partial", "Partial scan")
    } else {
        ("", "Scan complete")
    };
    let path = dir.join(format!("{stamp}{suffix}.json"));
    fs::write(&path, serde_json::to_vec(batch).map_err(io::Error::other)?)?;
    eprintln!(
        "{label}. Saved {} items to {}",
        batch.lots.len(),
        path.display()
    );
    {
        let _progress = Progress::show(format_args!("sync pending · uploading scan to Supabase"));
        client.send(batch).map_err(Error::Config)?;
    }
    eprintln!("Supabase accepted the scan");
    let mut remote = BTreeMap::new();
    let mut failed = 0;
    let requested = {
        let _progress = Progress::show(format_args!("loading verification queue"));
        client
            .rpc("requested_items", &json!({}))
            .map_err(Error::Config)?
    };
    let mut ids = requested
        .as_array()
        .ok_or_else(|| Error::Config("Invalid queue".into()))?
        .iter()
        .filter_map(Value::as_u64)
        .collect::<Vec<_>>();
    let queued = ids
        .iter()
        .copied()
        .collect::<std::collections::BTreeSet<_>>();
    ids.extend(
        batch
            .lots
            .iter()
            .map(|lot| lot.item)
            .filter(|id| !queued.contains(id)),
    );
    for (index, &item) in ids.iter().enumerate() {
        let result = {
            let _progress = Progress::show(format_args!(
                "Compare [{}/{}] item #{item}",
                index + 1,
                ids.len()
            ));
            let result = check(client, item);
            std::thread::sleep(Duration::from_secs(1));
            result
        };
        match result {
            Ok(rows) => {
                remote.insert(item, rows);
            }
            Err(error) => {
                failed += 1;
                eprintln!("{item} unverified: {error}");
                if failed >= 3 {
                    break;
                }
            }
        }
    }
    let changes = differences(batch, &remote);
    let review = dir.join(format!("{stamp}{suffix}.changes.json"));
    fs::write(
        &review,
        serde_json::to_vec_pretty(&changes).map_err(io::Error::other)?,
    )?;
    eprintln!(
        "{} differing lots saved in {}",
        changes.len(),
        review.display()
    );
    if failed > 0 {
        return Err(Error::Config("Incomplete Astrub read-back".into()));
    }
    let Ok(device) = std::env::var("HDV_ASTRUB_DRACONIROS_ID") else {
        eprintln!("Astrub read-only. Set HDV_ASTRUB_DRACONIROS_ID to enable publishing.");
        return Ok(());
    };
    publish(client, &changes, device.trim())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::upload::Lot;

    #[cfg(unix)]
    #[test]
    fn scanner_failure_syncs_final_lots_once_and_preserves_exit_failure() -> Result<()> {
        use std::{os::unix::process::ExitStatusExt, process::ExitStatus};
        let sample = |price| {
            Record::Lot(Lot {
                item: 16513,
                at: 1,
                kind: None,
                prices: vec![price, 1385, 10975, 105_000],
            })
        };
        let batch = compact([sample(149), sample(147)])?;
        for raw in [0, 256, 9] {
            let mut calls = 0;
            let result = finish(&batch, ExitStatus::from_raw(raw), |saved, partial| {
                calls += 1;
                assert_eq!(partial, raw != 0);
                assert_eq!(saved.lots.len(), 1);
                assert_eq!(saved.lots[0].prices[0], 147);
                Ok(())
            });
            assert_eq!(calls, 1);
            assert_eq!(result.is_err(), raw != 0);
        }
        let failed = finish(&batch, ExitStatus::from_raw(256), |_, _| {
            Err(Error::Config("offline".into()))
        });
        assert!(matches!(failed, Err(Error::Config(_))));
        Ok(())
    }

    #[test]
    fn market_view_preserves_total_and_checks_each_quantity() -> Result<()> {
        let change = json!({"item_id":13919,"lot_size":10,"price":7889,"observed_ms":1_234_567});
        let body = observation(&change, "device", "event", 1_235_000)?;
        assert_eq!(body["price"], 7889);
        assert_eq!(body["quantity"], 10);
        assert_eq!(body["captured_at"], 1234);
        assert_eq!(body["server_id"], 3);
        assert!(observation(&change, "device", "event", 1_234_567 + 3_600_000).is_err());
        assert!(!matches_lot(&json!([{"lot_size":1,"price":7889}]), &change));
        assert!(matches_lot(&json!([{"lot_size":10,"price":7889}]), &change));
        Ok(())
    }

    #[test]
    fn only_final_changed_totals_are_reported() -> Result<()> {
        let sample = |price| {
            Record::Lot(Lot {
                item: 13919,
                at: 1,
                kind: None,
                prices: vec![price, 7889, 0, 0],
            })
        };
        assert!(compact([]).is_err());
        let batch = compact([sample(692), sample(1487)])?;
        assert_eq!(batch.lots.len(), 1);
        assert_eq!(differences(&batch, &BTreeMap::new()), Vec::<Value>::new());
        let remote = BTreeMap::from([(13919, json!([{"lot_size":10,"price":7889}]))]);
        let changes = differences(&batch, &remote);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0]["price"], 1487);
        Ok(())
    }
}
