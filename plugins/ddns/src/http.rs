//! The tiny HTTPS surface both providers and the detector share.
//!
//! Replaces ddns-rs's `reqwest` + `tokio`: ureq with the `tls` feature is
//! rustls + webpki-roots, so the static musl build has no OpenSSL and no async
//! runtime. Same choice as `plugins/plugin-store`.

use serde_json::Value;
use std::time::Duration;

const USER_AGENT: &str = concat!("svcd-ddns/", env!("CARGO_PKG_VERSION"));
const MAX_BODY: usize = 1024 * 1024;

pub struct Http {
    agent: ureq::Agent,
}

impl Http {
    pub fn new() -> Self {
        Self {
            agent: ureq::AgentBuilder::new()
                .timeout_connect(Duration::from_secs(10))
                .redirects(5)
                .user_agent(USER_AGENT)
                .build(),
        }
    }

    /// `GET` a small text body (an IP echo service).
    pub fn text(&self, url: &str, timeout: Duration) -> Result<String, String> {
        let response = self
            .agent
            .get(url)
            .timeout(timeout)
            .call()
            .map_err(|error| describe(error, url))?;
        let body = response
            .into_string()
            .map_err(|error| format!("{url}: {error}"))?;
        if body.len() > MAX_BODY {
            return Err(format!("{url}: response is larger than {MAX_BODY} bytes"));
        }
        Ok(body.trim().to_string())
    }

    /// One JSON request. `body` is only sent for POST/PUT/PATCH.
    pub fn json(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, String)],
        body: Option<&Value>,
        timeout: Duration,
    ) -> Result<Value, String> {
        let mut request = self.agent.request(method, url).timeout(timeout);
        for (name, value) in headers {
            request = request.set(name, value);
        }
        let result = match body {
            Some(body) => {
                let text = serde_json::to_string(body).map_err(|error| error.to_string())?;
                request
                    .set("Content-Type", "application/json")
                    .send_string(&text)
            }
            None => request.call(),
        };
        let response = result.map_err(|error| describe(error, url))?;
        let text = response
            .into_string()
            .map_err(|error| format!("{url}: {error}"))?;
        serde_json::from_str(&text)
            .map_err(|error| format!("{url}: response is not JSON ({error}): {}", truncate(&text)))
    }
}

fn describe(error: ureq::Error, url: &str) -> String {
    match error {
        ureq::Error::Status(status, response) => {
            let body = response.into_string().unwrap_or_default();
            format!("{url}: HTTP {status}: {}", truncate(&body))
        }
        // ureq's transport error already names the URL it failed on; prefixing
        // it again produces `https://…: https://…: Connection Failed`.
        ureq::Error::Transport(error) => error.to_string(),
    }
}

fn truncate(text: &str) -> String {
    const LIMIT: usize = 400;
    if text.chars().count() <= LIMIT {
        return text.to_string();
    }
    let cut: String = text.chars().take(LIMIT).collect();
    format!("{cut}…")
}
