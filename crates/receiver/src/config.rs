use serde::Deserialize;
use std::path::Path;

#[derive(Debug, Deserialize, PartialEq)]
pub struct ReceiverConfig {
    pub sender: SenderSettings,
    pub retry: RetrySettings,
}

#[derive(Debug, Deserialize, PartialEq)]
pub struct SenderSettings {
    pub url: String,
    pub token: String,
    pub tls_ca_cert: Option<String>,
    #[serde(default)]
    pub tls_insecure: bool,
}

#[derive(Debug, Deserialize, PartialEq)]
pub struct RetrySettings {
    pub attempts: u32,
    pub backoff_ms: u64,
    pub spool_dir: String,
}

pub fn load(path: &Path) -> anyhow::Result<ReceiverConfig> {
    let raw = std::fs::read_to_string(path)?;
    let mut cfg: ReceiverConfig = toml::from_str(&raw)?;
    if let Ok(tok) = std::env::var("SENDER_TOKEN") {
        cfg.sender.token = tok;
    }
    Ok(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn write_tmp(contents: &str) -> tempfile::NamedTempFile {
        let mut f = tempfile::NamedTempFile::new().unwrap();
        f.write_all(contents.as_bytes()).unwrap();
        f
    }

    #[test]
    fn loads_full_config() {
        let _guard = ENV_LOCK.lock().unwrap();
        std::env::remove_var("SENDER_TOKEN");
        let f = write_tmp(
            r#"
[sender]
url = "https://s.example.com:8443/ingest"
token = "secret"
tls_ca_cert = "/etc/freepbx-tg/ca.pem"

[retry]
attempts = 3
backoff_ms = 500
spool_dir = "/var/spool/freepbx-tg"
"#,
        );
        let cfg = load(f.path()).unwrap();
        assert_eq!(cfg.sender.url, "https://s.example.com:8443/ingest");
        assert_eq!(cfg.sender.token, "secret");
        assert_eq!(
            cfg.sender.tls_ca_cert,
            Some("/etc/freepbx-tg/ca.pem".to_string())
        );
        assert!(!cfg.sender.tls_insecure);
        assert_eq!(cfg.retry.attempts, 3);
    }

    #[test]
    fn sender_token_env_overrides_toml() {
        let _guard = ENV_LOCK.lock().unwrap();
        let f = write_tmp(
            r#"
[sender]
url = "https://s.example.com/"
token = "from-toml"

[retry]
attempts = 1
backoff_ms = 100
spool_dir = "/tmp"
"#,
        );
        std::env::set_var("SENDER_TOKEN", "from-env");
        let cfg = load(f.path()).unwrap();
        std::env::remove_var("SENDER_TOKEN");
        assert_eq!(cfg.sender.token, "from-env");
    }
}
