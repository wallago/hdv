//! Keep capturing during login and while the user prepares the market.

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use tokio::sync::{mpsc::UnboundedReceiver, oneshot};

use crate::{
    capture::Startup,
    error::{Error, Result},
};

/// Ignore queued Enter presses before the prompt. A dedicated thread allows
/// Ctrl+C to exit without Tokio waiting on a blocked stdin task at shutdown.
fn enter(prompted: Arc<AtomicBool>) -> io::Result<oneshot::Receiver<io::Result<()>>> {
    let (tx, rx) = oneshot::channel();
    std::thread::Builder::new()
        .name("hdv-enter".into())
        .spawn(move || {
            let result = read_enter(io::stdin().lock(), &prompted);
            let _ = tx.send(result);
        })?;
    Ok(rx)
}

/// Only a blank, completed line after readiness authorizes the scan.
fn read_enter(mut input: impl io::BufRead, prompted: &AtomicBool) -> io::Result<()> {
    let mut line = String::new();
    loop {
        line.clear();
        if input.read_line(&mut line)? == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "Session closed before Enter",
            ));
        }
        if matches!(line.as_str(), "\n" | "\r\n") && prompted.load(Ordering::Acquire) {
            return Ok(());
        }
    }
}

/// Keep direct sniffer invocations noninteractive.
pub(super) async fn wait(mut events: UnboundedReceiver<Startup>) -> Result<()> {
    let Some(Startup::Listening(cached)) = events.recv().await else {
        return Err(Error::Config("Capture did not start".into()));
    };
    if std::env::var_os("HDV_SESSION").is_none() {
        return Ok(());
    }
    let panel = std::env::var_os("HDV_PANEL").is_some();
    let prompted = Arc::new(AtomicBool::new(false));
    let input = enter(Arc::clone(&prompted))?;
    let use_cache = std::env::var("HDV_USE_CACHE").as_deref() == Ok("1");
    confirm(
        events,
        use_cache.then_some(cached).filter(|n| *n > 0),
        panel,
        &prompted,
        input,
    )
    .await
}

/// Neither an installed capture filter nor a usable table alone starts input.
async fn confirm(
    mut events: UnboundedReceiver<Startup>,
    cache: Option<usize>,
    panel: bool,
    prompted: &AtomicBool,
    mut input: oneshot::Receiver<io::Result<()>>,
) -> Result<()> {
    let (count, source) = if let Some(cached) = cache {
        (cached, "cached")
    } else {
        if panel {
            eprintln!("@hdv listening yes");
            eprintln!("@hdv averages Log in to Dofus · waiting for live prices");
        } else {
            eprintln!("Listening for average prices. Log in to Dofus.");
        }
        let event = tokio::select! {
            event = events.recv() => event,
            _ = &mut input => return Err(Error::Scan("Terminal closed before average prices arrived".into())),
        };
        let Some(Startup::Live(count)) = event else {
            return Err(Error::Scan(
                "Capture stopped before average prices arrived".into(),
            ));
        };
        (count, "live")
    };
    if panel {
        eprintln!("@hdv averages {count} {source} prices · prepare the HDV");
        eprintln!("@hdv prompted yes");
    } else {
        eprintln!(
            "{count} {source} averages ready. Open the HDV, then press Enter here for the 5-second countdown."
        );
    }
    prompted.store(true, Ordering::Release);
    input
        .await
        .map_err(|_| Error::Scan("Session input stopped".into()))??;
    if panel {
        eprintln!("@hdv averages Waiting for an item match");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn live_prices_unlock_the_prompt_and_enter_releases_the_scan() -> Result<()> {
        for cache in [None, Some(250)] {
            let (send, events) = tokio::sync::mpsc::unbounded_channel();
            let (key, input) = oneshot::channel();
            let prompted = Arc::new(AtomicBool::new(false));
            let flag = Arc::clone(&prompted);
            let task =
                tokio::spawn(async move { confirm(events, cache, false, &flag, input).await });
            tokio::task::yield_now().await;
            if cache.is_none() {
                assert!(!prompted.load(Ordering::Acquire));
                assert!(send.send(Startup::Live(200)).is_ok());
            }
            tokio::task::yield_now().await;
            assert!(prompted.load(Ordering::Acquire));
            assert!(!task.is_finished());
            assert!(key.send(Ok(())).is_ok());
            task.await??;
        }
        Ok(())
    }

    #[test]
    fn early_enter_and_eof_never_authorize_scanning() {
        let ready = AtomicBool::new(false);
        assert!(read_enter(&b"\n"[..], &ready).is_err());
        ready.store(true, Ordering::Release);
        assert!(read_enter(&b"abc\n"[..], &ready).is_err());
        assert!(read_enter(&b"\r\n"[..], &ready).is_ok());
    }
}
