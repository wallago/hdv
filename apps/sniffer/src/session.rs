//! A single capture window. No remote work runs while the scanner is active.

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
    let batch = collect(options, output, args.window_id).await?;
    tokio::task::spawn_blocking(move || sync(&client, &batch)).await?
}

/// Start the scanner only when libpcap is listening. A failed scan discards the session.
async fn collect(mut options: Options, output: &str, window_id: Option<u64>) -> Result<Batch> {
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
        if !status.success() {
            return Err(Error::Config(format!(
                "Scanner stopped ({status}), no sync"
            )));
        }
        // Let the final response reach the capture loop before closing its channel.
        tokio::time::sleep(Duration::from_millis(500)).await;
        Ok(())
    };
    let outcome = tokio::select! {
        result = scan => result,
        result = &mut capture => {
            result??;
            return Err(Error::Config("Capture stopped before scan completion".into()));
        }
        _ = tokio::signal::ctrl_c() => Err(Error::Config("Scan cancelled, no sync".into())),
    };
    stop.store(true, Ordering::Relaxed);
    capture.await??;
    outcome?;
    compact(records)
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

/// Persist the finished batch before any network call. Keep differences for review only.
fn sync(client: &Client, batch: &Batch) -> Result<()> {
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
    let path = dir.join(format!("{stamp}.json"));
    fs::write(
        &path,
        serde_json::to_vec(batch).map_err(std::io::Error::other)?,
    )?;
    eprintln!(
        "Scan complete. Saved {} items to {}",
        batch.lots.len(),
        path.display()
    );
    client.send(batch).map_err(Error::Config)?;
    let mut remote = BTreeMap::new();
    let mut failed = 0;
    let requested = client
        .rpc("requested_items", &json!({}))
        .map_err(Error::Config)?;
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
    for item in ids {
        match check(client, item) {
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
        std::thread::sleep(Duration::from_secs(1));
    }
    let changes = differences(batch, &remote);
    let review = dir.join(format!("{stamp}.changes.json"));
    fs::write(
        &review,
        serde_json::to_vec_pretty(&changes).map_err(std::io::Error::other)?,
    )?;
    eprintln!(
        "{} differing lots for review in {}",
        changes.len(),
        review.display()
    );
    if failed > 0 {
        return Err(Error::Config("Incomplete Astrub read-back".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::upload::Lot;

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
