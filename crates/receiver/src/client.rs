use crate::config::{RetrySettings, SenderSettings};
use common::Payload;
use reqwest::blocking::Client;
use std::time::Duration;

pub fn build(s: &SenderSettings) -> anyhow::Result<Client> {
    let mut b = Client::builder().timeout(Duration::from_secs(30));
    if let Some(path) = &s.tls_ca_cert {
        let pem = std::fs::read(path)?;
        let cert = reqwest::Certificate::from_pem(&pem)?;
        b = b.add_root_certificate(cert).tls_built_in_root_certs(false);
    }
    if s.tls_insecure {
        b = b.danger_accept_invalid_certs(true);
    }
    Ok(b.build()?)
}

pub fn post_once(c: &Client, url: &str, token: &str, p: &Payload) -> anyhow::Result<()> {
    let resp = c.post(url).bearer_auth(token).json(p).send()?;
    resp.error_for_status()?;
    Ok(())
}

pub fn send_with_retry(c: &Client, s: &SenderSettings, r: &RetrySettings, p: &Payload) -> bool {
    let attempts = r.attempts.max(1);
    for attempt in 1..=attempts {
        match post_once(c, &s.url, &s.token, p) {
            Ok(()) => return true,
            Err(e) => {
                tracing::warn!(attempt, error = %e, "post to sender failed");
                if attempt < attempts {
                    std::thread::sleep(Duration::from_millis(r.backoff_ms));
                }
            }
        }
    }
    false
}
