//! A single capture window with background wave synchronization.

mod pipeline;

use std::{
    collections::BTreeMap,
    fs,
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
    config::Config,
    error::{Error, Result},
    upload::{Batch, Client, Record},
};

/// Lot positions in the sniffer payload.
const SIZES: [u64; 4] = [1, 10, 100, 1000];

/// Run a single check, manual entry or scan using the existing config.
pub(crate) async fn run(args: &Args, options: Options, config: &Config) -> Result<()> {
    if !config.supabase.url.starts_with("https://") {
        return Err(Error::Config(
            "Set [supabase] url to an HTTPS project".into(),
        ));
    }
    let client =
        Client::new(&config.supabase.url, &config.supabase.key()?).with_astrub(&config.astrub);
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
    pipeline::run(
        options,
        output,
        args.window_id,
        args.no_top,
        client,
        &config.supabase,
    )
    .await
}

/// Build the scanner command, preserving the default rewind unless explicitly disabled.
fn scanner_command(output: &str, window_id: Option<u64>, no_top: bool) -> tokio::process::Command {
    let mut scanner = tokio::process::Command::new("hdv-scan");
    if let Some(id) = window_id {
        scanner.arg("--window-id").arg(id.to_string());
    }
    scanner.args(["--output", output, "--scan-item"]);
    if tracing::enabled!(tracing::Level::DEBUG) {
        scanner.arg("-vv");
    } else if std::env::var_os("HDV_PANEL").is_none() {
        scanner.arg("-v");
    }
    if !no_top {
        scanner.arg("--top");
    }
    scanner.kill_on_drop(true);
    scanner
}

/// Start the scanner only when libpcap is listening. Drain even after a scanner failure.
async fn collect(
    mut options: Options,
    output: &str,
    window_id: Option<u64>,
    no_top: bool,
    sender: mpsc::Sender<Record>,
) -> Result<std::process::ExitStatus> {
    let (ready, listening) = mpsc::channel();
    let mut scanner = scanner_command(output, window_id, no_top);
    // Private socket pair inherited as stdin. No filesystem endpoint or daemon.
    match std::os::unix::net::UnixDatagram::pair().and_then(|(writer, reader)| {
        writer.set_nonblocking(true)?;
        Ok((writer, reader))
    }) {
        Ok((writer, reader)) => {
            if let Err(error) = writer.send(b"ready\n") {
                tracing::warn!(%error, "Could not send session greeting");
            }
            options.hints = Some(Arc::new(writer));
            scanner
                .stdin(std::process::Stdio::from(std::os::fd::OwnedFd::from(
                    reader,
                )))
                .env("HDV_HINTS", "1");
            tracing::info!(
                "Open or reopen the HDV during the focus countdown to capture average prices"
            );
        }
        Err(error) => tracing::warn!(%error, "No live hints, using visual scanning"),
    }
    options.records = Some(sender);
    options.ready = Some(ready);
    let stop = Arc::new(AtomicBool::new(false));
    let mut capture = tokio::spawn(capture::run(options, Arc::clone(&stop)));
    let scan = async {
        tokio::task::spawn_blocking(move || listening.recv())
            .await?
            .map_err(|_| Error::Config("Capture did not start".into()))?;
        if std::env::var_os("HDV_PANEL").is_some() {
            eprintln!("@hdv averages Open or reopen HDV during countdown");
        }
        let status = scanner.status().await?;
        if std::env::var_os("HDV_PANEL").is_some() {
            eprintln!("@hdv draining yes");
        }
        // Let the final response reach the capture loop before closing its channel.
        tokio::time::sleep(Duration::from_millis(500)).await;
        Ok::<_, Error>(status)
    };
    let outcome = tokio::select! {
        biased;
        _ = tokio::signal::ctrl_c() => Err(Error::Scan("Scan cancelled".into())),
        result = scan => result,
        result = &mut capture => {
            result??;
            return Err(Error::Config("Capture stopped before scan completion".into()));
        }
    };
    stop.store(true, Ordering::Relaxed);
    capture.await??;
    outcome
}

/// Retain the final observation per item, including unavailable lots.
/// A wave may contain only chart history or average prices.
fn compact(records: impl IntoIterator<Item = Record>) -> Batch {
    let mut latest = BTreeMap::new();
    let mut batch = Batch::default();
    for record in records {
        if let Record::Lot(lot) = record {
            latest.insert(lot.item, lot);
        } else {
            batch.push(record);
        }
    }
    batch.lots = latest.into_values().collect();
    batch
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

/// Publish consecutive changes for one item together, then refresh its Supabase cache.
fn publish(
    client: &Client,
    changes: &[Value],
    device: &str,
    totals: &mut pipeline::Totals,
) -> Result<()> {
    let verified_before = totals.verified;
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
            tracing::debug!(
                "Publish [{position}/{}] item #{item} ×{} · {} K",
                changes.len(),
                change["lot_size"],
                change["price"]
            );
            if let Err(error) = client.publish(&body) {
                failure = Some(format!(
                    "Astrub item {item} x{} failed: {error}",
                    change["lot_size"]
                ));
                break;
            }
            accepted.push(change);
            totals.submitted += 1;
            client.pause();
        }
        if !accepted.is_empty() {
            let rows = {
                tracing::debug!(
                    "Verify [{position}/{}] item #{item} · {} lots",
                    changes.len(),
                    accepted.len()
                );
                let result = check(client, item)?;
                client.pause();
                result
            };
            for change in accepted {
                if matches_lot(&rows, change) {
                    totals.verified += 1;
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
    if totals.verified - verified_before != changes.len() {
        return Err(Error::Config("Incomplete Astrub verification".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::upload::Lot;

    #[test]
    fn scanner_rewinds_only_by_default() {
        for no_top in [false, true] {
            let cmd = scanner_command("auto", Some(5), no_top);
            let args = cmd.as_std().get_args().collect::<Vec<_>>();
            assert_eq!(args.contains(&std::ffi::OsStr::new("--top")), !no_top);
            assert!(args.contains(&std::ffi::OsStr::new("--scan-item")));
            assert!(args.contains(&std::ffi::OsStr::new("--window-id")));
        }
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
    fn only_final_changed_totals_are_reported() {
        let sample = |price| {
            Record::Lot(Lot {
                item: 13919,
                at: 1,
                kind: None,
                prices: vec![price, 7889, 0, 0],
            })
        };
        assert_eq!(compact([]).lots, []);
        let batch = compact([sample(692), sample(1487)]);
        assert_eq!(batch.lots.len(), 1);
        assert_eq!(differences(&batch, &BTreeMap::new()), Vec::<Value>::new());
        let remote = BTreeMap::from([(13919, json!([{"lot_size":10,"price":7889}]))]);
        let changes = differences(&batch, &remote);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0]["price"], 1487);
    }
}
