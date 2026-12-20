//! The HTTP call to Supabase.

use std::{sync::Arc, time::Duration};

use ureq::{
    Agent,
    tls::{Certificate, RootCerts, TlsConfig},
};

use super::{Batch, Sink};

/// How long one upload may take before it counts as failed.
const TIMEOUT: Duration = Duration::from_secs(30);

/// Posts batches to the `ingest` function of a Supabase project, through its
/// REST API (`/rest/v1/rpc/ingest`).
pub(crate) struct Client {
    /// The HTTP client.
    agent: Agent,
    /// Full URL of the `ingest` endpoint.
    endpoint: String,
    /// Secret key, sent as `apikey`.
    key: String,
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
        }
    }
}

impl Client {
    /// Read public prices without attaching any database credentials.
    pub(crate) fn history(&self, item: u64) -> Result<serde_json::Value, String> {
        let response = self
            .agent
            .get(format!(
                "https://www.astrub.net/api/history.php?server_id=3&item_id={item}"
            ))
            .call()
            .map_err(|e| e.to_string())?;
        Self::json(response)
    }

    /// Send only public observation fields, without the Supabase key.
    pub(crate) fn publish(&self, body: &serde_json::Value) -> Result<(), String> {
        self.post_observation("https://www.astrub.net/api/companion/prices.php", body)
    }

    /// Reject application errors even when the HTTP request succeeded.
    fn post_observation(&self, url: &str, body: &serde_json::Value) -> Result<(), String> {
        let response = self
            .agent
            .post(url)
            .header(
                "User-Agent",
                concat!("hdv-sniffer/", env!("CARGO_PKG_VERSION")),
            )
            .content_type("application/json")
            .send(body.to_string())
            .map_err(|e| e.to_string())?;
        let reply = Self::json(response)?;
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
            ("429 Too Many Requests", r#"{"ok":true}"#, false),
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

    #[test]
    fn debug_hides_the_key() {
        let client = Client::new("https://x.supabase.co/", "sb_secret_abc");
        let debug = format!("{client:?}");
        assert!(!debug.contains("sb_secret"), "{debug}");
        assert!(debug.contains("https://x.supabase.co/rest/v1/rpc/ingest"));
    }
}
