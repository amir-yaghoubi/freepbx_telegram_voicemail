use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;

#[derive(Debug, Deserialize)]
pub struct SenderConfig {
    pub server: ServerSettings,
    pub telegram: TelegramSettings,
    #[serde(default)]
    pub audio: AudioSettings,
}

// bind/tls_cert/tls_key are used in main.rs; integration tests pull this module
// via #[path] and only exercise `token`, so they appear unused in that context.
#[allow(dead_code)]
#[derive(Debug, Deserialize)]
pub struct ServerSettings {
    pub bind: String,
    pub token: String,
    pub tls_cert: String,
    pub tls_key: String,
}

#[derive(Debug, Deserialize)]
pub struct TelegramSettings {
    pub bot_token: String,
    pub proxy: Option<String>,
    pub routing: Routing,
}

#[derive(Debug, Deserialize)]
pub struct Routing {
    pub default_chat_id: String,
    #[serde(flatten)]
    pub map: HashMap<String, String>,
}

impl Routing {
    pub fn resolve(&self, recipient: &str) -> &str {
        self.map
            .get(recipient)
            .map(String::as_str)
            .unwrap_or(self.default_chat_id.as_str())
    }
}

#[derive(Debug, Deserialize)]
pub struct AudioSettings {
    #[serde(default = "default_ffmpeg")]
    pub ffmpeg_path: String,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            ffmpeg_path: default_ffmpeg(),
        }
    }
}

fn default_ffmpeg() -> String {
    "ffmpeg".to_string()
}

pub fn load(path: &Path) -> anyhow::Result<SenderConfig> {
    let raw = std::fs::read_to_string(path)?;
    let mut cfg: SenderConfig = toml::from_str(&raw)?;
    if let Ok(t) = std::env::var("SENDER_TOKEN") {
        cfg.server.token = t;
    }
    if let Ok(t) = std::env::var("BOT_TOKEN") {
        cfg.telegram.bot_token = t;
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

    fn routing() -> Routing {
        let mut map = HashMap::new();
        map.insert("ext1001@localhost".to_string(), "-100one".to_string());
        Routing {
            default_chat_id: "-100default".into(),
            map,
        }
    }

    #[test]
    fn loads_routing_and_defaults() {
        let _guard = ENV_LOCK.lock().unwrap();
        std::env::remove_var("SENDER_TOKEN");
        std::env::remove_var("BOT_TOKEN");
        let f = write_tmp(
            r#"
[server]
bind = "0.0.0.0:8443"
token = "secret"
tls_cert = "/c.pem"
tls_key = "/k.pem"

[telegram]
bot_token = "12345:ABC"
proxy = "socks5://127.0.0.1:1080"

[telegram.routing]
default_chat_id = "-100default"
"ext1001@localhost" = "-100one"
"ext1002@localhost" = "222"
"#,
        );
        let cfg = load(f.path()).unwrap();
        assert_eq!(cfg.audio.ffmpeg_path, "ffmpeg"); // default applied
        assert_eq!(
            cfg.telegram.proxy.as_deref(),
            Some("socks5://127.0.0.1:1080")
        );
        assert_eq!(cfg.telegram.routing.default_chat_id, "-100default");
        assert_eq!(
            cfg.telegram.routing.map.get("ext1001@localhost").unwrap(),
            "-100one"
        );
        // default_chat_id must NOT leak into the flattened map
        assert!(!cfg.telegram.routing.map.contains_key("default_chat_id"));
    }

    #[test]
    fn resolve_mapped_recipient() {
        assert_eq!(routing().resolve("ext1001@localhost"), "-100one");
    }

    #[test]
    fn resolve_unmapped_falls_back_to_default() {
        assert_eq!(routing().resolve("ext9999@localhost"), "-100default");
    }
}
