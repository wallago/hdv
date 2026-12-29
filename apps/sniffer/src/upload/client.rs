//! The HTTP call to Supabase.

use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use serde::Deserialize;
use ureq::{
    Agent,
    tls::{Certificate, RootCerts, TlsConfig},
};

use super::{Batch, Sink};

/// How long one upload may take before it counts as failed.
const TIMEOUT: Duration = Duration::from_secs(30);

/// Default pause between Astrub requests, in milliseconds.
const PAUSE_MS: u64 = 250;

/// Longest pause that refusals lead to, unless the configured one is longer.
const MAX_PAUSE_MS: u64 = 2000;

/// How many times one refused Astrub request is sent again.
const RETRIES: u32 = 3;

/// First wait before a retry when Astrub names none. It doubles each time.
const BACKOFF: Duration = Duration::from_secs(5);

/// Longest wait Astrub may ask for before the request counts as failed.
const MAX_WAIT: Duration = Duration::from_secs(60);

/// The `[astrub]` table of the config file.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct AstrubConfig {
    /// Milliseconds to wait between two Astrub requests. Defaults to 250.
    pub(crate) pause_ms: u64,
}

impl Default for AstrubConfig {
    fn default() -> Self {
        Self { pause_ms: PAUSE_MS }
    }
}

/// Posts batches to the `ingest` function of a Supabase project, through its
/// REST API (`/rest/v1/rpc/ingest`).
pub(crate) struct Client {
    /// The HTTP client.
    agent: Agent,
    /// Full URL of the `ingest` endpoint.
    endpoint: String,
    /// Secret key, sent as `apikey`.
    key: String,
    /// Current pause between Astrub requests, in milliseconds.
    pause_ms: AtomicU64,
    /// First wait before a retry, shortened by the tests.
    backoff: Duration,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print the key.
        f.debug_struct("Client")
            .field("endpoint", &self.endpoint)
            .finish_non_exhaustive()
    }
}

impl Client {
    /// A client for the project at `url`, like `https://<ref>.supabase.co`.
    pub(crate) fn new(url: &str, key: &str) -> Self {
        let certs = rustls_native_certs::load_native_certs();
        for error in &certs.errors {
            tracing::warn!("Skipping a system certificate: {error}");
        }
        let roots: Vec<Certificate<'static>> = certs
            .certs
            .iter()
            .map(|der| Certificate::from_der(der.as_ref()).to_owned())
            .collect();
        // ring, not aws-lc-rs: aws-lc's OpenSSL licence isn't in deny.toml.
        // ring lacks post-quantum key exchange, which prices don't need.
        #[expect(deprecated, reason = "ring has no post-quantum key exchange")]
        let provider = rustls::crypto::ring::default_provider();
        let tls = TlsConfig::builder()
            .unversioned_rustls_crypto_provider(Arc::new(provider))
            .root_certs(RootCerts::new_with_certs(&roots))
            .build();
        let agent = Agent::config_builder()
            .tls_config(tls)
            .timeout_global(Some(TIMEOUT))
            .http_status_as_error(false)
            .build()
            .new_agent();
        Self {
            agent,
            endpoint: format!("{}/rest/v1/rpc/ingest", url.trim_end_matches('/')),
            key: key.to_owned(),
            pause_ms: AtomicU64::new(PAUSE_MS),
            backoff: BACKOFF,
        }
    }
}

impl Client {
    /// The same client, waiting `config.pause_ms` between Astrub requests.
    pub(crate) fn with_astrub(mut self, config: &AstrubConfig) -> Self {
        self.pause_ms = AtomicU64::new(config.pause_ms);
        self
    }

    /// Read public prices without attaching any database credentials.
    pub(crate) fn history(&self, item: u64) -> Result<serde_json::Value, String> {
        let url = format!("https://www.astrub.net/api/history.php?server_id=3&item_id={item}");
        self.retry(|| self.agent.get(&url).call())
    }

    /// Leave Astrub some time before the next request.
    pub(crate) fn pause(&self) {
        std::thread::sleep(Duration::from_millis(self.pause_ms.load(Ordering::Relaxed)));
    }

    /// Send an Astrub request, again after a wait while it answers "too many
    /// requests". Each refusal also doubles the pause for the rest of the run.
    fn retry(
        &self,
        send: impl Fn() -> Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    ) -> Result<serde_json::Value, String> {
        let mut backoff = self.backoff;
        for _ in 0..RETRIES {
            let response = send().map_err(|e| e.to_string())?;
            if response.status() != ureq::http::StatusCode::TOO_MANY_REQUESTS {
                return Self::json(response);
            }
            let pause = self.pause_ms.load(Ordering::Relaxed);
            let slower = (pause.max(PAUSE_MS) * 2).min(MAX_PAUSE_MS).max(pause);
            self.pause_ms.store(slower, Ordering::Relaxed);
            let wait = response
                .headers()
                .get("retry-after")
                .and_then(|value| value.to_str().ok()?.trim().parse().ok())
                .map_or(backoff, Duration::from_secs);
            if wait > MAX_WAIT {
                return Err(format!(
                    "HTTP {}, retry after {} s",
                    response.status(),
                    wait.as_secs()
                ));
            }
            std::thread::sleep(wait);
            backoff *= 2;
        }
        Self::json(send().map_err(|e| e.to_string())?)
    }

    /// Send only public observation fields, without the Supabase key.
    pub(crate) fn publish(&self, body: &serde_json::Value) -> Result<(), String> {
        self.post_observation("https://www.astrub.net/api/companion/prices.php", body)
    }

    /// Reject application errors even when the HTTP request succeeded.
    fn post_observation(&self, url: &str, body: &serde_json::Value) -> Result<(), String> {
        let body = body.to_string();
        let reply = self.retry(|| {
            self.agent
                .post(url)
                .header(
                    "User-Agent",
                    concat!("hdv-sniffer/", env!("CARGO_PKG_VERSION")),
                )
                .content_type("application/json")
                .send(&body)
        })?;
        if reply["ok"] != true {
            return Err(reply["error"]
                .as_str()
                .unwrap_or("Unconfirmed submission")
                .to_owned());
        }
        Ok(())
    }

    /// Calls a fixed function on the configured Supabase project.
    pub(crate) fn rpc(
        &self,
        name: &str,
        body: &serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let base = self.endpoint.trim_end_matches("/ingest");
        let response = self
            .agent
            .post(format!("{base}/{name}"))
            .header("apikey", &self.key)
            .content_type("application/json")
            .send(body.to_string())
            .map_err(|e| e.to_string())?;
        Self::json(response)
    }

    /// Reject error pages, even if they contain JSON.
    fn json(mut response: ureq::http::Response<ureq::Body>) -> Result<serde_json::Value, String> {
        if !response.status().is_success() {
            return Err(format!("HTTP {}", response.status()));
        }
        let text = response
            .body_mut()
            .read_to_string()
            .map_err(|e| e.to_string())?;
        serde_json::from_str(&text).map_err(|e| e.to_string())
    }
}

impl Sink for Client {
    fn send(&self, batch: &Batch) -> Result<(), String> {
        let body = serde_json::json!({ "batch": batch }).to_string();
        let mut response = self
            .agent
            .post(&self.endpoint)
            .header("apikey", &self.key)
            .content_type("application/json")
            .send(body)
            .map_err(|error| error.to_string())?;
        let status = response.status();
        if status.is_success() {
            return Ok(());
        }
        let text = response.body_mut().read_to_string().unwrap_or_default();
        Err(format!("{status}: {text}"))
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        thread,
    };

    use pretty_assertions::assert_eq;

    use super::*;

    /// Serves one request with `status`, and returns what it received.
    fn serve_once(
        status: &str,
        payload: &'static str,
    ) -> std::io::Result<(String, thread::JoinHandle<String>)> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let url = format!("http://{}", listener.local_addr()?);
        let status = status.to_owned();
        let handle = thread::spawn(move || {
            let Ok((stream, _)) = listener.accept() else {
                return String::new();
            };
            let mut reader = BufReader::new(stream);
            let mut head = String::new();
            let mut length = 0;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap_or(0);
                }
                head.push_str(&line);
            }
            let mut body = vec![0; length];
            let _ = reader.read_exact(&mut body);
            let reply = format!(
                "HTTP/1.1 {status}\r\ncontent-length: {}\r\n\r\n{payload}",
                payload.len()
            );
            let _ = reader.get_mut().write_all(reply.as_bytes());
            format!("{head}\r\n{}", String::from_utf8_lossy(&body))
        });
        Ok((url, handle))
    }

    #[test]
    fn posts_the_batch_with_the_key() -> std::io::Result<()> {
        let (url, server) = serve_once("204 No Content", "")?;
        let client = Client::new(&url, "sb_secret_abc");
        assert_eq!(client.send(&Batch::default()), Ok(()));
        let request = server.join().unwrap_or_default();
        assert!(
            request.starts_with("POST /rest/v1/rpc/ingest "),
            "{request}"
        );
        assert!(request.contains("apikey: sb_secret_abc"), "{request}");
        assert!(
            request.ends_with(r#"{"batch":{"averages":[],"lots":[]}}"#),
            "{request}"
        );
        Ok(())
    }

    #[test]
    fn an_error_status_fails() -> std::io::Result<()> {
        let (url, server) = serve_once("401 Unauthorized", "no")?;
        let client = Client::new(&url, "bad");
        let result = client.send(&Batch::default());
        let _ = server.join();
        assert!(
            matches!(&result, Err(error) if error.starts_with("401")),
            "{result:?}"
        );
        Ok(())
    }

    #[test]
    fn public_requests_isolate_credentials_and_require_acceptance() -> std::io::Result<()> {
        for (status, response, success) in [
            ("200 OK", r#"{"ok":true}"#, true),
            ("200 OK", r#"{"ok":false}"#, false),
            ("503 Service Unavailable", r#"{"ok":true}"#, false),
        ] {
            let (url, server) = serve_once(status, response)?;
            let client = Client::new(&url, "private-key");
            let body = serde_json::json!({"quantity":10,"price":7889});
            assert_eq!(client.post_observation(&url, &body).is_ok(), success);
            let request = server.join().unwrap_or_default();
            assert!(request.starts_with("POST / "));
            assert!(request.ends_with(&body.to_string()));
            assert!(!request.contains("private-key"));
        }
        Ok(())
    }

    /// Answers one connection per reply, in order, and returns the bodies received.
    fn serve(
        replies: Vec<&'static str>,
    ) -> std::io::Result<(String, thread::JoinHandle<Vec<String>>)> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let url = format!("http://{}", listener.local_addr()?);
        let handle = thread::spawn(move || {
            let mut bodies = Vec::new();
            for reply in replies {
                let Ok((stream, _)) = listener.accept() else {
                    break;
                };
                let mut reader = BufReader::new(stream);
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0; length];
                let _ = reader.read_exact(&mut body);
                bodies.push(String::from_utf8_lossy(&body).into_owned());
                let _ = reader.get_mut().write_all(reply.as_bytes());
            }
            bodies
        });
        Ok((url, handle))
    }

    /// A refusal that names no wait.
    const REFUSED: &str =
        "HTTP/1.1 429 Too Many Requests\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";

    /// A client that retries without slowing the tests down.
    fn impatient(url: &str) -> Client {
        Client {
            backoff: Duration::from_millis(1),
            ..Client::new(url, "private-key")
        }
    }

    #[test]
    fn a_refused_observation_is_sent_again_and_slows_the_rest() -> std::io::Result<()> {
        let accepted =
            "HTTP/1.1 200 OK\r\ncontent-length: 11\r\nconnection: close\r\n\r\n{\"ok\":true}";
        let (url, server) = serve(vec![REFUSED, REFUSED, accepted])?;
        let client = impatient(&url);
        let body = serde_json::json!({"event_id":"same"});
        assert_eq!(client.post_observation(&url, &body), Ok(()));
        assert_eq!(server.join().unwrap_or_default(), vec![body.to_string(); 3]);
        assert_eq!(client.pause_ms.load(Ordering::Relaxed), PAUSE_MS * 4);
        Ok(())
    }

    #[test]
    fn a_refusal_never_shortens_the_configured_pause() -> std::io::Result<()> {
        for (pause_ms, slower) in [(0, PAUSE_MS * 2), (1500, MAX_PAUSE_MS), (5000, 5000)] {
            let (url, server) = serve(vec![REFUSED; 1])?;
            let client = Client {
                backoff: Duration::ZERO,
                ..Client::new(&url, "private-key").with_astrub(&AstrubConfig { pause_ms })
            };
            assert_eq!(client.pause_ms.load(Ordering::Relaxed), pause_ms);
            // The retry finds the server gone; only the pause matters here.
            let _ = client.post_observation(&url, &serde_json::json!({}));
            let _ = server.join();
            assert_eq!(client.pause_ms.load(Ordering::Relaxed), slower);
        }
        Ok(())
    }

    #[test]
    fn repeated_refusals_and_long_waits_fail() -> std::io::Result<()> {
        let long = "HTTP/1.1 429 Too Many Requests\r\nretry-after: 3600\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
        for replies in [vec![REFUSED; 4], vec![long]] {
            let sent = replies.len();
            let (url, server) = serve(replies)?;
            let client = impatient(&url);
            let result = client.post_observation(&url, &serde_json::json!({}));
            assert!(
                matches!(&result, Err(error) if error.starts_with("HTTP 429")),
                "{result:?}"
            );
            assert_eq!(server.join().unwrap_or_default().len(), sent);
        }
        Ok(())
    }

    #[test]
    fn debug_hides_the_key() {
        let client = Client::new("https://x.supabase.co/", "sb_secret_abc");
        let debug = format!("{client:?}");
        assert!(!debug.contains("sb_secret"), "{debug}");
        assert!(debug.contains("https://x.supabase.co/rest/v1/rpc/ingest"));
    }
}
