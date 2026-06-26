# FreePBX → Telegram Bridge (Rust) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Rewrite the Python FreePBX→Telegram voicemail bridge as two Rust binaries (a stdin-fed `receiver` on the FreePBX host and a long-lived HTTPS `sender` service) that forward every FreePBX notification email — voicemail (with audio) and missed-call — to Telegram.

**Architecture:** A Cargo workspace with three crates: `common` (the shared `Payload` JSON contract), `receiver` (short-lived CLI: parse email from stdin → POST over authenticated HTTPS, retry+spool on failure), and `sender` (Axum HTTPS service: auth, recipient→chat routing, ffmpeg transcode WAV→OGG/Opus with fallback, Telegram Bot API with optional http/https/socks5 proxy).

**Tech Stack:** Rust 2021, serde/serde_json, toml, mail-parser, base64, reqwest (rustls), tokio, axum + axum-server (rustls), chrono, clap, tempfile, tracing. Tests use httpmock and tower oneshot.

## Global Constraints

- Edition: `2021`. MSRV: Rust `1.75+`.
- Two binaries, separately deployable: `freepbx-tg-receiver`, `freepbx-tg-sender`.
- One TOML config file per binary; config files root-owned, mode `0600`.
- Secrets overridable by env vars: `SENDER_TOKEN` (both sides' shared token), `BOT_TOKEN` (Telegram bot token).
- Inter-service transport: HTTPS POST of the `Payload` JSON with `Authorization: Bearer <token>`; self-signed cert pinned via `tls_ca_cert`, with `tls_insecure` escape hatch.
- No `pickle`/unsafe deserialization — strict serde JSON only.
- Audio: transcode WAV→OGG/Opus via ffmpeg for `sendVoice`; on missing/failed ffmpeg, fall back to `sendAudio` with the original WAV.
- Routing: by email recipient address; `default_chat_id` fallback.
- Reliability: receiver retries with backoff, then spools to disk; drains spool on each run.
- Proxy URL scheme selects type (`http`/`https`/`socks5`); lives in sender config only.
- Crate versions (pin in Cargo.toml): `serde` 1 (derive), `serde_json` 1, `toml` 0.8, `mail-parser` 0.9, `base64` 0.22, `reqwest` 0.12 (default-features = false), `chrono` 0.4, `clap` 4 (derive), `tokio` 1, `axum` 0.7, `axum-server` 0.7 (tls-rustls), `tempfile` 3, `tracing` 0.1, `tracing-subscriber` 0.3; dev: `httpmock` 0.7, `tower` 0.5.

---

### Task 1: Workspace + `common` crate (Payload contract)

**Files:**
- Create: `Cargo.toml` (workspace root)
- Create: `crates/common/Cargo.toml`
- Create: `crates/common/src/lib.rs`
- Create: `.gitignore`

**Interfaces:**
- Produces: `common::Payload { routing_key: String, subject: String, text: String, datetime: String, audio: Option<AudioAttachment> }` and `common::AudioAttachment { format: String, data_b64: String }`. Both derive `Debug, Clone, PartialEq, Serialize, Deserialize`. `audio` uses `#[serde(skip_serializing_if = "Option::is_none")]`.

- [ ] **Step 1: Create the workspace root `Cargo.toml`**

```toml
[workspace]
resolver = "2"
members = ["crates/common", "crates/receiver", "crates/sender"]

[workspace.package]
edition = "2021"
rust-version = "1.75"
license = "MIT"

[workspace.dependencies]
serde = { version = "1", features = ["derive"] }
serde_json = "1"
toml = "0.8"
mail-parser = "0.9"
base64 = "0.22"
chrono = { version = "0.4", default-features = false, features = ["clock"] }
clap = { version = "4", features = ["derive"] }
tracing = "0.1"
tracing-subscriber = { version = "0.3", features = ["env-filter"] }
tempfile = "3"
httpmock = "0.7"
common = { path = "crates/common" }
```

- [ ] **Step 2: Create `.gitignore`**

```gitignore
/target
**/*.rs.bk
Cargo.lock
```

- [ ] **Step 3: Create `crates/common/Cargo.toml`**

```toml
[package]
name = "common"
version = "0.1.0"
edition.workspace = true
rust-version.workspace = true

[dependencies]
serde.workspace = true
serde_json.workspace = true
```

- [ ] **Step 4: Write the failing test in `crates/common/src/lib.rs`**

```rust
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Payload {
    pub routing_key: String,
    pub subject: String,
    pub text: String,
    pub datetime: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio: Option<AudioAttachment>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioAttachment {
    pub format: String,
    pub data_b64: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_without_audio_omits_field() {
        let p = Payload {
            routing_key: "ext1001@localhost".into(),
            subject: "Missed call from John".into(),
            text: "body".into(),
            datetime: "2026-06-26T11:39:00Z".into(),
            audio: None,
        };
        let json = serde_json::to_string(&p).unwrap();
        assert!(!json.contains("audio"), "audio field must be omitted when None");
        let back: Payload = serde_json::from_str(&json).unwrap();
        assert_eq!(p, back);
    }

    #[test]
    fn payload_with_audio_roundtrips() {
        let p = Payload {
            routing_key: "ext1001@localhost".into(),
            subject: "New voicemail".into(),
            text: "body".into(),
            datetime: "2026-06-26T11:39:00Z".into(),
            audio: Some(AudioAttachment { format: "wav".into(), data_b64: "QUJD".into() }),
        };
        let json = serde_json::to_string(&p).unwrap();
        let back: Payload = serde_json::from_str(&json).unwrap();
        assert_eq!(p, back);
    }
}
```

- [ ] **Step 5: Run tests to verify they pass**

Run: `cargo test -p common`
Expected: PASS (2 tests)

- [ ] **Step 6: Commit**

```bash
git add Cargo.toml .gitignore crates/common
git commit -m "feat(common): add Payload contract and workspace"
```

---

### Task 2: Receiver config loading

**Files:**
- Create: `crates/receiver/Cargo.toml`
- Create: `crates/receiver/src/config.rs`
- Create: `crates/receiver/src/main.rs` (temporary `mod` wiring only)

**Interfaces:**
- Produces: `config::ReceiverConfig { sender: SenderSettings, retry: RetrySettings }`; `SenderSettings { url: String, token: String, tls_ca_cert: Option<String>, tls_insecure: bool (default false) }`; `RetrySettings { attempts: u32, backoff_ms: u64, spool_dir: String }`. Function `config::load(path: &Path) -> anyhow::Result<ReceiverConfig>` which applies the `SENDER_TOKEN` env override to `sender.token` when set.

- [ ] **Step 1: Create `crates/receiver/Cargo.toml`**

```toml
[package]
name = "receiver"
version = "0.1.0"
edition.workspace = true
rust-version.workspace = true

[[bin]]
name = "freepbx-tg-receiver"
path = "src/main.rs"

[dependencies]
common.workspace = true
serde = { workspace = true }
serde_json.workspace = true
toml.workspace = true
mail-parser.workspace = true
base64.workspace = true
chrono.workspace = true
clap.workspace = true
tracing.workspace = true
tracing-subscriber.workspace = true
anyhow = "1"
reqwest = { version = "0.12", default-features = false, features = ["blocking", "json", "rustls-tls"] }

[dev-dependencies]
httpmock.workspace = true
tempfile.workspace = true
```

- [ ] **Step 2: Write the failing test in `crates/receiver/src/config.rs`**

```rust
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

    fn write_tmp(contents: &str) -> tempfile::NamedTempFile {
        let mut f = tempfile::NamedTempFile::new().unwrap();
        f.write_all(contents.as_bytes()).unwrap();
        f
    }

    #[test]
    fn loads_full_config() {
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
        assert_eq!(cfg.sender.tls_insecure, false);
        assert_eq!(cfg.retry.attempts, 3);
    }
}
```

- [ ] **Step 3: Create minimal `crates/receiver/src/main.rs` so the crate builds**

```rust
mod config;

fn main() {
    // wired up fully in Task 6
}
```

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test -p receiver config::`
Expected: PASS (1 test)

- [ ] **Step 5: Commit**

```bash
git add crates/receiver
git commit -m "feat(receiver): TOML config loading with SENDER_TOKEN override"
```

---

### Task 3: Receiver email parsing

**Files:**
- Create: `crates/receiver/src/email.rs`
- Create: `crates/receiver/tests/fixtures/voicemail.eml`
- Create: `crates/receiver/tests/fixtures/missed_call.eml`
- Modify: `crates/receiver/src/main.rs` (add `mod email;`)

**Interfaces:**
- Consumes: `common::{Payload, AudioAttachment}`.
- Produces: `email::parse_email(raw: &[u8]) -> anyhow::Result<Payload>`. Recipient → `routing_key` (first `To` address, lowercased; empty string if absent). First attachment whose content-type major is `audio` OR whose filename ends `.wav` → `AudioAttachment { format: "wav", data_b64 }`. `datetime` = email Date as RFC3339, else `Utc::now()`.

- [ ] **Step 1: Create `crates/receiver/tests/fixtures/voicemail.eml`**

```
From: voicemail@pbx.local
To: ext1001@localhost
Subject: New voicemail from 5551234
Date: Fri, 26 Jun 2026 11:39:00 +0000
MIME-Version: 1.0
Content-Type: multipart/mixed; boundary="BOUND"

--BOUND
Content-Type: text/plain

You have a new voicemail.
--BOUND
Content-Type: audio/x-wav; name="msg.wav"
Content-Transfer-Encoding: base64
Content-Disposition: attachment; filename="msg.wav"

UklGRiQAAABXQVZFZm10IBAAAAABAAEAQB8AAIA+AAACABAAZGF0YQAAAAA=
--BOUND--
```

- [ ] **Step 2: Create `crates/receiver/tests/fixtures/missed_call.eml`**

```
From: pbx@pbx.local
To: ext1002@localhost
Subject: Missed call from John Doe
Date: Fri, 26 Jun 2026 12:00:00 +0000
Content-Type: text/plain

Incoming call to extension 1002 was not answered. CallerID: 5559999
```

- [ ] **Step 3: Write the failing tests in `crates/receiver/src/email.rs`**

```rust
use anyhow::anyhow;
use base64::Engine;
use chrono::Utc;
use common::{AudioAttachment, Payload};
use mail_parser::{MessageParser, MimeHeaders};

pub fn parse_email(raw: &[u8]) -> anyhow::Result<Payload> {
    let msg = MessageParser::default()
        .parse(raw)
        .ok_or_else(|| anyhow!("could not parse email"))?;

    let routing_key = msg
        .to()
        .and_then(|addr| addr.first())
        .and_then(|a| a.address())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let subject = msg.subject().unwrap_or_default().to_string();
    let text = msg.body_text(0).map(|c| c.into_owned()).unwrap_or_default();
    let datetime = msg
        .date()
        .map(|d| d.to_rfc3339())
        .unwrap_or_else(|| Utc::now().to_rfc3339());

    let audio = msg.attachments().find_map(|att| {
        let is_audio = att
            .content_type()
            .map(|ct| ct.ctype().eq_ignore_ascii_case("audio"))
            .unwrap_or(false);
        let is_wav = att
            .attachment_name()
            .map(|n| n.to_ascii_lowercase().ends_with(".wav"))
            .unwrap_or(false);
        if is_audio || is_wav {
            let b64 = base64::engine::general_purpose::STANDARD.encode(att.contents());
            Some(AudioAttachment { format: "wav".into(), data_b64: b64 })
        } else {
            None
        }
    });

    Ok(Payload { routing_key, subject, text, datetime, audio })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_voicemail_with_audio() {
        let raw = include_bytes!("../tests/fixtures/voicemail.eml");
        let p = parse_email(raw).unwrap();
        assert_eq!(p.routing_key, "ext1001@localhost");
        assert_eq!(p.subject, "New voicemail from 5551234");
        assert!(p.audio.is_some(), "voicemail must carry audio");
        assert_eq!(p.audio.unwrap().format, "wav");
    }

    #[test]
    fn parses_missed_call_without_audio() {
        let raw = include_bytes!("../tests/fixtures/missed_call.eml");
        let p = parse_email(raw).unwrap();
        assert_eq!(p.routing_key, "ext1002@localhost");
        assert!(p.subject.starts_with("Missed call from"));
        assert!(p.audio.is_none(), "missed call must have no audio");
        assert!(p.text.contains("not answered"));
    }

    #[test]
    fn rejects_garbage() {
        // mail-parser is lenient; assert routing_key is empty for headerless junk
        let p = parse_email(b"this is not an email").unwrap();
        assert_eq!(p.routing_key, "");
    }
}
```

- [ ] **Step 4: Add `mod email;` to `crates/receiver/src/main.rs`**

```rust
mod config;
mod email;

fn main() {
    // wired up fully in Task 6
}
```

- [ ] **Step 5: Run tests to verify they pass**

Run: `cargo test -p receiver email::`
Expected: PASS (3 tests)

- [ ] **Step 6: Commit**

```bash
git add crates/receiver
git commit -m "feat(receiver): parse voicemail/missed-call emails into Payload"
```

---

### Task 4: Receiver spool (write + drain)

**Files:**
- Create: `crates/receiver/src/spool.rs`
- Modify: `crates/receiver/src/main.rs` (add `mod spool;`)

**Interfaces:**
- Consumes: `common::Payload`.
- Produces:
  - `spool::write(dir: &Path, payload: &Payload) -> anyhow::Result<PathBuf>` — writes `<dir>/<unix_nanos>-<rand>.json`, creating `dir` if missing.
  - `spool::list(dir: &Path) -> Vec<PathBuf>` — all `*.json` files (empty vec if dir absent).
  - `spool::remove(path: &Path) -> std::io::Result<()>`.

- [ ] **Step 1: Write the failing test in `crates/receiver/src/spool.rs`**

```rust
use common::Payload;
use std::path::{Path, PathBuf};

pub fn write(dir: &Path, payload: &Payload) -> anyhow::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let name = format!("{nanos}-{:x}.json", rand_suffix());
    let path = dir.join(name);
    std::fs::write(&path, serde_json::to_vec(payload)?)?;
    Ok(path)
}

pub fn list(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().map(|x| x == "json").unwrap_or(false))
        .collect();
    out.sort();
    out
}

pub fn remove(path: &Path) -> std::io::Result<()> {
    std::fs::remove_file(path)
}

fn rand_suffix() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    std::collections::hash_map::RandomState::new().build_hasher().finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Payload {
        Payload {
            routing_key: "ext1001@localhost".into(),
            subject: "s".into(),
            text: "t".into(),
            datetime: "2026-06-26T11:39:00Z".into(),
            audio: None,
        }
    }

    #[test]
    fn write_then_list_then_remove_roundtrips() {
        let dir = tempfile::tempdir().unwrap();
        let p = write(dir.path(), &sample()).unwrap();
        let listed = list(dir.path());
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0], p);

        let loaded: Payload =
            serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        assert_eq!(loaded, sample());

        remove(&p).unwrap();
        assert!(list(dir.path()).is_empty());
    }

    #[test]
    fn list_missing_dir_is_empty() {
        assert!(list(Path::new("/nonexistent/spool/xyz")).is_empty());
    }
}
```

- [ ] **Step 2: Add `mod spool;` to `crates/receiver/src/main.rs`**

```rust
mod config;
mod email;
mod spool;

fn main() {
    // wired up fully in Task 6
}
```

- [ ] **Step 3: Run tests to verify they pass**

Run: `cargo test -p receiver spool::`
Expected: PASS (2 tests)

- [ ] **Step 4: Commit**

```bash
git add crates/receiver
git commit -m "feat(receiver): on-disk spool write/list/remove"
```

---

### Task 5: Receiver HTTPS client with retry

**Files:**
- Create: `crates/receiver/src/client.rs`
- Create: `crates/receiver/tests/client_retry.rs`
- Modify: `crates/receiver/src/main.rs` (add `mod client;`)

**Interfaces:**
- Consumes: `config::SenderSettings`, `config::RetrySettings`, `common::Payload`.
- Produces:
  - `client::build(s: &SenderSettings) -> anyhow::Result<reqwest::blocking::Client>` — adds pinned CA from `tls_ca_cert`, sets `danger_accept_invalid_certs` when `tls_insecure`.
  - `client::post_once(c: &Client, url: &str, token: &str, p: &Payload) -> anyhow::Result<()>` — bearer auth, JSON body, errors on non-2xx.
  - `client::send_with_retry(c: &Client, s: &SenderSettings, r: &RetrySettings, p: &Payload) -> bool` — up to `r.attempts` tries with `r.backoff_ms` sleep between; returns success.

- [ ] **Step 1: Write `crates/receiver/src/client.rs`**

```rust
use crate::config::{RetrySettings, SenderSettings};
use common::Payload;
use reqwest::blocking::Client;
use std::time::Duration;

pub fn build(s: &SenderSettings) -> anyhow::Result<Client> {
    let mut b = Client::builder().timeout(Duration::from_secs(30));
    if let Some(path) = &s.tls_ca_cert {
        let pem = std::fs::read(path)?;
        let cert = reqwest::Certificate::from_pem(&pem)?;
        b = b.add_root_certificate(cert);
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
```

- [ ] **Step 2: Add `mod client;` to `crates/receiver/src/main.rs`**

```rust
mod client;
mod config;
mod email;
mod spool;

fn main() {
    // wired up fully in Task 6
}
```

- [ ] **Step 3: Write the failing integration test `crates/receiver/tests/client_retry.rs`**

```rust
use common::Payload;
use httpmock::prelude::*;

// Pull module code in via a path include so the integration test can call it.
#[path = "../src/config.rs"]
mod config;
#[path = "../src/client.rs"]
mod client;

fn sample() -> Payload {
    Payload {
        routing_key: "ext1001@localhost".into(),
        subject: "s".into(),
        text: "t".into(),
        datetime: "2026-06-26T11:39:00Z".into(),
        audio: None,
    }
}

#[test]
fn posts_with_bearer_and_succeeds() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(POST)
            .path("/ingest")
            .header("authorization", "Bearer secret");
        then.status(200);
    });

    let s = config::SenderSettings {
        url: server.url("/ingest"),
        token: "secret".into(),
        tls_ca_cert: None,
        tls_insecure: false,
    };
    let r = config::RetrySettings { attempts: 3, backoff_ms: 1, spool_dir: "/tmp".into() };
    let c = client::build(&s).unwrap();

    assert!(client::send_with_retry(&c, &s, &r, &sample()));
    m.assert();
}

#[test]
fn retries_then_fails_when_server_errors() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(POST).path("/ingest");
        then.status(500);
    });

    let s = config::SenderSettings {
        url: server.url("/ingest"),
        token: "secret".into(),
        tls_ca_cert: None,
        tls_insecure: false,
    };
    let r = config::RetrySettings { attempts: 3, backoff_ms: 1, spool_dir: "/tmp".into() };
    let c = client::build(&s).unwrap();

    assert!(!client::send_with_retry(&c, &s, &r, &sample()));
    assert_eq!(m.hits(), 3);
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p receiver --test client_retry`
Expected: PASS (2 tests)

- [ ] **Step 5: Commit**

```bash
git add crates/receiver
git commit -m "feat(receiver): HTTPS client with bearer auth and retry"
```

---

### Task 6: Receiver `main` wiring (stdin → drain → send → spool)

**Files:**
- Modify: `crates/receiver/src/main.rs`

**Interfaces:**
- Consumes: all receiver modules.
- Behavior: parse CLI (`--config`, default `/etc/freepbx-tg/receiver.toml`); init tracing; load config; build client; **drain spool first** (send each spooled payload, remove on success); read stdin to bytes; parse to `Payload`; `send_with_retry`; on failure `spool::write`. Exit non-zero only when the email cannot be parsed.

- [ ] **Step 1: Replace `crates/receiver/src/main.rs` with full wiring**

```rust
mod client;
mod config;
mod email;
mod spool;

use clap::Parser;
use std::io::Read;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(name = "freepbx-tg-receiver")]
struct Cli {
    #[arg(long, default_value = "/etc/freepbx-tg/receiver.toml")]
    config: PathBuf,
}

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info".into()),
        )
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();
    let cfg = match config::load(&cli.config) {
        Ok(c) => c,
        Err(e) => {
            tracing::error!(error = %e, "failed to load config");
            return ExitCode::FAILURE;
        }
    };
    let http = match client::build(&cfg.sender) {
        Ok(c) => c,
        Err(e) => {
            tracing::error!(error = %e, "failed to build http client");
            return ExitCode::FAILURE;
        }
    };

    let spool_dir = std::path::Path::new(&cfg.retry.spool_dir);
    drain_spool(&http, &cfg, spool_dir);

    let mut raw = Vec::new();
    if let Err(e) = std::io::stdin().read_to_end(&mut raw) {
        tracing::error!(error = %e, "failed to read stdin");
        return ExitCode::FAILURE;
    }

    let payload = match email::parse_email(&raw) {
        Ok(p) => p,
        Err(e) => {
            tracing::error!(error = %e, "could not parse email");
            return ExitCode::FAILURE; // Postfix records the failure
        }
    };

    if !client::send_with_retry(&http, &cfg.sender, &cfg.retry, &payload) {
        match spool::write(spool_dir, &payload) {
            Ok(p) => tracing::warn!(path = %p.display(), "sender unreachable; spooled payload"),
            Err(e) => tracing::error!(error = %e, "failed to spool payload after send failure"),
        }
    }
    ExitCode::SUCCESS
}

fn drain_spool(http: &reqwest::blocking::Client, cfg: &config::ReceiverConfig, dir: &std::path::Path) {
    for path in spool::list(dir) {
        let Ok(bytes) = std::fs::read(&path) else { continue };
        let Ok(payload) = serde_json::from_slice::<common::Payload>(&bytes) else {
            tracing::warn!(path = %path.display(), "removing unreadable spool file");
            let _ = spool::remove(&path);
            continue;
        };
        if client::send_with_retry(http, &cfg.sender, &cfg.retry, &payload) {
            let _ = spool::remove(&path);
            tracing::info!(path = %path.display(), "drained spooled payload");
        }
    }
}
```

- [ ] **Step 2: Verify the whole crate builds and all receiver tests pass**

Run: `cargo test -p receiver`
Expected: PASS (config + email + spool + client_retry tests)

- [ ] **Step 3: Manual smoke test against a mock**

Run:
```bash
cat > /tmp/recv.toml <<'EOF'
[sender]
url = "http://127.0.0.1:9999/ingest"
token = "secret"
[retry]
attempts = 1
backoff_ms = 1
spool_dir = "/tmp/freepbx-tg-spool"
EOF
cat crates/receiver/tests/fixtures/missed_call.eml | \
  cargo run -p receiver -- --config /tmp/recv.toml
ls /tmp/freepbx-tg-spool
```
Expected: no server running → payload is spooled; `ls` shows one `.json` file.

- [ ] **Step 4: Commit**

```bash
git add crates/receiver
git commit -m "feat(receiver): wire stdin parsing, spool drain, send, and spool-on-failure"
```

---

### Task 7: Sender config loading (server, telegram, routing, proxy, audio)

**Files:**
- Create: `crates/sender/Cargo.toml`
- Create: `crates/sender/src/config.rs`
- Create: `crates/sender/src/main.rs` (temporary `mod` wiring only)

**Interfaces:**
- Produces:
  - `config::SenderConfig { server: ServerSettings, telegram: TelegramSettings, audio: AudioSettings }`
  - `ServerSettings { bind: String, token: String, tls_cert: String, tls_key: String }`
  - `TelegramSettings { bot_token: String, proxy: Option<String>, routing: Routing }`
  - `Routing { default_chat_id: String, #[serde(flatten)] map: HashMap<String, String> }`
  - `AudioSettings { ffmpeg_path: String (default "ffmpeg") }`
  - `config::load(path: &Path) -> anyhow::Result<SenderConfig>` applying env overrides: `SENDER_TOKEN` → `server.token`, `BOT_TOKEN` → `telegram.bot_token`.

- [ ] **Step 1: Create `crates/sender/Cargo.toml`**

```toml
[package]
name = "sender"
version = "0.1.0"
edition.workspace = true
rust-version.workspace = true

[[bin]]
name = "freepbx-tg-sender"
path = "src/main.rs"

[dependencies]
common.workspace = true
serde = { workspace = true }
serde_json.workspace = true
toml.workspace = true
base64.workspace = true
clap.workspace = true
tracing.workspace = true
tracing-subscriber.workspace = true
anyhow = "1"
tokio = { version = "1", features = ["rt-multi-thread", "macros", "process", "io-util"] }
axum = "0.7"
axum-server = { version = "0.7", features = ["tls-rustls"] }
reqwest = { version = "0.12", default-features = false, features = ["json", "multipart", "rustls-tls", "socks"] }
tempfile.workspace = true

[dev-dependencies]
httpmock.workspace = true
tower = { version = "0.5", features = ["util"] }
```

- [ ] **Step 2: Write the failing test in `crates/sender/src/config.rs`**

```rust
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

#[derive(Debug, Deserialize)]
pub struct AudioSettings {
    #[serde(default = "default_ffmpeg")]
    pub ffmpeg_path: String,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self { ffmpeg_path: default_ffmpeg() }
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

    fn write_tmp(contents: &str) -> tempfile::NamedTempFile {
        let mut f = tempfile::NamedTempFile::new().unwrap();
        f.write_all(contents.as_bytes()).unwrap();
        f
    }

    #[test]
    fn loads_routing_and_defaults() {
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
        assert_eq!(cfg.telegram.proxy.as_deref(), Some("socks5://127.0.0.1:1080"));
        assert_eq!(cfg.telegram.routing.default_chat_id, "-100default");
        assert_eq!(cfg.telegram.routing.map.get("ext1001@localhost").unwrap(), "-100one");
        // default_chat_id must NOT leak into the flattened map
        assert!(!cfg.telegram.routing.map.contains_key("default_chat_id"));
    }
}
```

- [ ] **Step 3: Create minimal `crates/sender/src/main.rs`**

```rust
mod config;

fn main() {
    // wired up fully in Task 12
}
```

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test -p sender config::`
Expected: PASS (1 test)

- [ ] **Step 5: Commit**

```bash
git add crates/sender
git commit -m "feat(sender): TOML config with routing, proxy, env overrides"
```

---

### Task 8: Sender routing resolution

**Files:**
- Modify: `crates/sender/src/config.rs` (add `Routing::resolve` + test)

**Interfaces:**
- Produces: `Routing::resolve(&self, recipient: &str) -> &str` — returns mapped chat_id for `recipient`, else `default_chat_id`.

- [ ] **Step 1: Add the method and failing test to `crates/sender/src/config.rs`**

Add after the `Routing` struct:

```rust
impl Routing {
    pub fn resolve(&self, recipient: &str) -> &str {
        self.map
            .get(recipient)
            .map(String::as_str)
            .unwrap_or(self.default_chat_id.as_str())
    }
}
```

Add to the `tests` module:

```rust
    fn routing() -> Routing {
        let mut map = HashMap::new();
        map.insert("ext1001@localhost".to_string(), "-100one".to_string());
        Routing { default_chat_id: "-100default".into(), map }
    }

    #[test]
    fn resolve_mapped_recipient() {
        assert_eq!(routing().resolve("ext1001@localhost"), "-100one");
    }

    #[test]
    fn resolve_unmapped_falls_back_to_default() {
        assert_eq!(routing().resolve("ext9999@localhost"), "-100default");
    }
```

- [ ] **Step 2: Run tests to verify they pass**

Run: `cargo test -p sender config::`
Expected: PASS (3 tests)

- [ ] **Step 3: Commit**

```bash
git add crates/sender
git commit -m "feat(sender): recipient->chat_id routing with default fallback"
```

---

### Task 9: Sender audio transcode (ffmpeg + fallback)

**Files:**
- Create: `crates/sender/src/audio.rs`
- Modify: `crates/sender/src/main.rs` (add `mod audio;`)

**Interfaces:**
- Produces:
  - `enum audio::PreparedAudio { Voice(Vec<u8>) /* ogg/opus */, Audio(Vec<u8>) /* wav fallback */ }`
  - `audio::prepare(ffmpeg_path: &str, wav: &[u8]) -> PreparedAudio` — transcode to OGG/Opus; on any error return `Audio(wav.to_vec())`.
  - `audio::transcode_to_opus(ffmpeg_path: &str, wav: &[u8]) -> anyhow::Result<Vec<u8>>` — uses temp files and `ffmpeg -i in.wav -c:a libopus -f ogg out.ogg`.

- [ ] **Step 1: Write `crates/sender/src/audio.rs`**

```rust
use std::io::Write;
use std::process::Command;

pub enum PreparedAudio {
    Voice(Vec<u8>),
    Audio(Vec<u8>),
}

pub fn prepare(ffmpeg_path: &str, wav: &[u8]) -> PreparedAudio {
    match transcode_to_opus(ffmpeg_path, wav) {
        Ok(ogg) => PreparedAudio::Voice(ogg),
        Err(e) => {
            tracing::warn!(error = %e, "ffmpeg transcode failed; falling back to WAV");
            PreparedAudio::Audio(wav.to_vec())
        }
    }
}

pub fn transcode_to_opus(ffmpeg_path: &str, wav: &[u8]) -> anyhow::Result<Vec<u8>> {
    let dir = tempfile::tempdir()?;
    let in_path = dir.path().join("in.wav");
    let out_path = dir.path().join("out.ogg");
    {
        let mut f = std::fs::File::create(&in_path)?;
        f.write_all(wav)?;
    }
    let status = Command::new(ffmpeg_path)
        .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(&in_path)
        .args(["-c:a", "libopus", "-f", "ogg"])
        .arg(&out_path)
        .status()?;
    if !status.success() {
        anyhow::bail!("ffmpeg exited with status {status}");
    }
    Ok(std::fs::read(&out_path)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_ffmpeg_falls_back_to_audio() {
        let wav = b"RIFF....WAVE";
        match prepare("definitely-not-a-real-ffmpeg-binary", wav) {
            PreparedAudio::Audio(bytes) => assert_eq!(bytes, wav),
            PreparedAudio::Voice(_) => panic!("expected fallback to WAV"),
        }
    }
}
```

- [ ] **Step 2: Add `mod audio;` to `crates/sender/src/main.rs`**

```rust
mod audio;
mod config;

fn main() {
    // wired up fully in Task 12
}
```

- [ ] **Step 3: Run test to verify it passes**

Run: `cargo test -p sender audio::`
Expected: PASS (1 test — fallback path; transcode path is exercised in manual/integration testing where ffmpeg exists)

- [ ] **Step 4: Commit**

```bash
git add crates/sender
git commit -m "feat(sender): ffmpeg WAV->OGG/Opus transcode with WAV fallback"
```

---

### Task 10: Sender Telegram client (sendMessage/sendVoice/sendAudio + proxy)

**Files:**
- Create: `crates/sender/src/telegram.rs`
- Create: `crates/sender/tests/telegram_api.rs`
- Modify: `crates/sender/src/main.rs` (add `mod telegram;`)

**Interfaces:**
- Produces:
  - `telegram::Telegram { client: reqwest::Client, api_base: String, bot_token: String }`
  - `Telegram::new(bot_token: &str, proxy: Option<&str>) -> anyhow::Result<Self>` — builds reqwest client; sets `reqwest::Proxy::all(proxy)` when present; `api_base = "https://api.telegram.org"`.
  - `Telegram::with_api_base(self, base: String) -> Self` — for tests.
  - `async fn send_message(&self, chat_id: &str, text: &str) -> anyhow::Result<()>`
  - `async fn send_voice(&self, chat_id: &str, ogg: Vec<u8>, caption: &str) -> anyhow::Result<()>`
  - `async fn send_audio(&self, chat_id: &str, wav: Vec<u8>, caption: &str) -> anyhow::Result<()>`

- [ ] **Step 1: Write `crates/sender/src/telegram.rs`**

```rust
use reqwest::multipart::{Form, Part};

pub struct Telegram {
    client: reqwest::Client,
    api_base: String,
    bot_token: String,
}

impl Telegram {
    pub fn new(bot_token: &str, proxy: Option<&str>) -> anyhow::Result<Self> {
        let mut b = reqwest::Client::builder();
        if let Some(p) = proxy {
            b = b.proxy(reqwest::Proxy::all(p)?);
        }
        Ok(Self {
            client: b.build()?,
            api_base: "https://api.telegram.org".to_string(),
            bot_token: bot_token.to_string(),
        })
    }

    pub fn with_api_base(mut self, base: String) -> Self {
        self.api_base = base;
        self
    }

    fn url(&self, method: &str) -> String {
        format!("{}/bot{}/{}", self.api_base, self.bot_token, method)
    }

    pub async fn send_message(&self, chat_id: &str, text: &str) -> anyhow::Result<()> {
        let resp = self
            .client
            .post(self.url("sendMessage"))
            .form(&[("chat_id", chat_id), ("text", text)])
            .send()
            .await?;
        resp.error_for_status()?;
        Ok(())
    }

    pub async fn send_voice(&self, chat_id: &str, ogg: Vec<u8>, caption: &str) -> anyhow::Result<()> {
        self.send_media("sendVoice", "voice", "voicemail.ogg", chat_id, ogg, caption).await
    }

    pub async fn send_audio(&self, chat_id: &str, wav: Vec<u8>, caption: &str) -> anyhow::Result<()> {
        self.send_media("sendAudio", "audio", "voicemail.wav", chat_id, wav, caption).await
    }

    async fn send_media(
        &self,
        method: &str,
        field: &str,
        filename: &'static str,
        chat_id: &str,
        bytes: Vec<u8>,
        caption: &str,
    ) -> anyhow::Result<()> {
        let part = Part::bytes(bytes).file_name(filename);
        let form = Form::new()
            .text("chat_id", chat_id.to_string())
            .text("caption", caption.to_string())
            .part(field.to_string(), part);
        let resp = self.client.post(self.url(method)).multipart(form).send().await?;
        resp.error_for_status()?;
        Ok(())
    }
}
```

- [ ] **Step 2: Add `mod telegram;` to `crates/sender/src/main.rs`**

```rust
mod audio;
mod config;
mod telegram;

fn main() {
    // wired up fully in Task 12
}
```

- [ ] **Step 3: Write the failing integration test `crates/sender/tests/telegram_api.rs`**

```rust
use httpmock::prelude::*;

#[path = "../src/telegram.rs"]
mod telegram;

#[tokio::test]
async fn send_message_hits_correct_endpoint() {
    let server = MockServer::start_async().await;
    let m = server
        .mock_async(|when, then| {
            when.method(POST).path("/bot12345:ABC/sendMessage");
            then.status(200).body("{\"ok\":true}");
        })
        .await;

    let tg = telegram::Telegram::new("12345:ABC", None)
        .unwrap()
        .with_api_base(server.base_url());
    tg.send_message("-100chat", "hello").await.unwrap();
    m.assert_async().await;
}

#[tokio::test]
async fn send_voice_uses_multipart_sendvoice() {
    let server = MockServer::start_async().await;
    let m = server
        .mock_async(|when, then| {
            when.method(POST).path("/bot12345:ABC/sendVoice");
            then.status(200).body("{\"ok\":true}");
        })
        .await;

    let tg = telegram::Telegram::new("12345:ABC", None)
        .unwrap()
        .with_api_base(server.base_url());
    tg.send_voice("-100chat", b"oggdata".to_vec(), "New voicemail")
        .await
        .unwrap();
    m.assert_async().await;
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p sender --test telegram_api`
Expected: PASS (2 tests)

- [ ] **Step 5: Commit**

```bash
git add crates/sender
git commit -m "feat(sender): Telegram client with proxy, send message/voice/audio"
```

---

### Task 11: Sender HTTPS ingest handler (auth + routing + dispatch)

**Files:**
- Create: `crates/sender/src/server.rs`
- Create: `crates/sender/tests/ingest_handler.rs`
- Modify: `crates/sender/src/main.rs` (add `mod server;`)

**Interfaces:**
- Consumes: `config::SenderConfig`, `telegram::Telegram`, `audio`, `common::Payload`.
- Produces:
  - `server::AppState { token: String, routing: config::Routing, ffmpeg_path: String, telegram: Arc<telegram::Telegram> }`
  - `server::router(state: Arc<AppState>) -> axum::Router` with `POST /ingest`.
  - Handler behavior: missing/wrong bearer → `401`; malformed JSON → `400` (Axum default); else resolve chat, `send_message(subject + "\n\n" + text)`, and if `audio` present decode base64 → `audio::prepare` → `send_voice`/`send_audio`; Telegram error → `502`; success → `200`.

- [ ] **Step 1: Write `crates/sender/src/server.rs`**

```rust
use crate::{audio, config, telegram};
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::post,
    Json, Router,
};
use base64::Engine;
use common::Payload;
use std::sync::Arc;

pub struct AppState {
    pub token: String,
    pub routing: config::Routing,
    pub ffmpeg_path: String,
    pub telegram: Arc<telegram::Telegram>,
}

pub fn router(state: Arc<AppState>) -> Router {
    Router::new().route("/ingest", post(ingest)).with_state(state)
}

fn authorized(headers: &HeaderMap, token: &str) -> bool {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(|v| v == format!("Bearer {token}"))
        .unwrap_or(false)
}

async fn ingest(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(payload): Json<Payload>,
) -> StatusCode {
    if !authorized(&headers, &state.token) {
        return StatusCode::UNAUTHORIZED;
    }
    let chat_id = state.routing.resolve(&payload.routing_key).to_string();

    let body = if payload.text.is_empty() {
        payload.subject.clone()
    } else {
        format!("{}\n\n{}", payload.subject, payload.text)
    };
    if let Err(e) = state.telegram.send_message(&chat_id, &body).await {
        tracing::error!(error = %e, "telegram sendMessage failed");
        return StatusCode::BAD_GATEWAY;
    }

    if let Some(att) = payload.audio {
        let Ok(wav) = base64::engine::general_purpose::STANDARD.decode(att.data_b64.as_bytes())
        else {
            tracing::error!("invalid base64 audio");
            return StatusCode::BAD_REQUEST;
        };
        let result = match audio::prepare(&state.ffmpeg_path, &wav) {
            audio::PreparedAudio::Voice(ogg) => {
                state.telegram.send_voice(&chat_id, ogg, &payload.subject).await
            }
            audio::PreparedAudio::Audio(wav) => {
                state.telegram.send_audio(&chat_id, wav, &payload.subject).await
            }
        };
        if let Err(e) = result {
            tracing::error!(error = %e, "telegram audio send failed");
            return StatusCode::BAD_GATEWAY;
        }
    }
    StatusCode::OK
}
```

- [ ] **Step 2: Add `mod server;` to `crates/sender/src/main.rs`**

```rust
mod audio;
mod config;
mod server;
mod telegram;

fn main() {
    // wired up fully in Task 12
}
```

- [ ] **Step 3: Write the failing integration test `crates/sender/tests/ingest_handler.rs`**

```rust
use axum::body::Body;
use axum::http::{Request, StatusCode};
use httpmock::prelude::*;
use std::collections::HashMap;
use std::sync::Arc;
use tower::ServiceExt;

#[path = "../src/audio.rs"]
mod audio;
#[path = "../src/config.rs"]
mod config;
#[path = "../src/telegram.rs"]
mod telegram;
#[path = "../src/server.rs"]
mod server;

fn state(api_base: String) -> Arc<server::AppState> {
    let mut map = HashMap::new();
    map.insert("ext1001@localhost".to_string(), "-100one".to_string());
    let tg = telegram::Telegram::new("12345:ABC", None)
        .unwrap()
        .with_api_base(api_base);
    Arc::new(server::AppState {
        token: "secret".into(),
        routing: config::Routing { default_chat_id: "-100default".into(), map },
        ffmpeg_path: "ffmpeg".into(),
        telegram: Arc::new(tg),
    })
}

fn post_json(token: Option<&str>, body: &str) -> Request<Body> {
    let mut b = Request::builder().method("POST").uri("/ingest").header("content-type", "application/json");
    if let Some(t) = token {
        b = b.header("authorization", format!("Bearer {t}"));
    }
    b.body(Body::from(body.to_string())).unwrap()
}

#[tokio::test]
async fn rejects_missing_token() {
    let app = server::router(state("http://127.0.0.1:1".into()));
    let resp = app
        .oneshot(post_json(None, r#"{"routing_key":"x","subject":"s","text":"t","datetime":"d"}"#))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn forwards_text_message_to_mapped_chat() {
    let server = MockServer::start_async().await;
    let m = server
        .mock_async(|when, then| {
            when.method(POST)
                .path("/bot12345:ABC/sendMessage")
                .body_contains("-100one");
            then.status(200).body("{\"ok\":true}");
        })
        .await;

    let app = server::router(state(server.base_url()));
    let resp = app
        .oneshot(post_json(
            Some("secret"),
            r#"{"routing_key":"ext1001@localhost","subject":"Missed call","text":"body","datetime":"d"}"#,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    m.assert_async().await;
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p sender --test ingest_handler`
Expected: PASS (2 tests)

- [ ] **Step 5: Commit**

```bash
git add crates/sender
git commit -m "feat(sender): ingest handler with bearer auth, routing, dispatch"
```

---

### Task 12: Sender `main` wiring (TLS server bootstrap)

**Files:**
- Modify: `crates/sender/src/main.rs`

**Interfaces:**
- Behavior: parse CLI (`--config`, default `/etc/freepbx-tg/sender.toml`); init tracing; load config; build `Telegram`; build `AppState` + router; serve over TLS via `axum_server::bind_rustls` using `tls_cert`/`tls_key`; bind to `server.bind`.

- [ ] **Step 1: Replace `crates/sender/src/main.rs` with full wiring**

```rust
mod audio;
mod config;
mod server;
mod telegram;

use axum_server::tls_rustls::RustlsConfig;
use clap::Parser;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Parser)]
#[command(name = "freepbx-tg-sender")]
struct Cli {
    #[arg(long, default_value = "/etc/freepbx-tg/sender.toml")]
    config: PathBuf,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info".into()),
        )
        .init();

    let cli = Cli::parse();
    let cfg = config::load(&cli.config)?;

    let tg = telegram::Telegram::new(&cfg.telegram.bot_token, cfg.telegram.proxy.as_deref())?;
    let state = Arc::new(server::AppState {
        token: cfg.server.token.clone(),
        routing: cfg.telegram.routing,
        ffmpeg_path: cfg.audio.ffmpeg_path.clone(),
        telegram: Arc::new(tg),
    });
    let app = server::router(state);

    let addr: SocketAddr = cfg.server.bind.parse()?;
    let tls = RustlsConfig::from_pem_file(&cfg.server.tls_cert, &cfg.server.tls_key).await?;
    tracing::info!(%addr, "sender listening (TLS)");
    axum_server::bind_rustls(addr, tls)
        .serve(app.into_make_service())
        .await?;
    Ok(())
}
```

- [ ] **Step 2: Verify the whole crate builds and all sender tests pass**

Run: `cargo test -p sender`
Expected: PASS (config + audio + telegram_api + ingest_handler tests)

- [ ] **Step 3: Manual end-to-end smoke test (self-signed TLS, no real Telegram)**

Run:
```bash
# generate a self-signed cert/key
openssl req -x509 -newkey rsa:2048 -nodes -keyout /tmp/key.pem -out /tmp/cert.pem \
  -days 1 -subj "/CN=localhost" 2>/dev/null
cat > /tmp/send.toml <<'EOF'
[server]
bind = "127.0.0.1:8443"
token = "secret"
tls_cert = "/tmp/cert.pem"
tls_key = "/tmp/key.pem"
[telegram]
bot_token = "12345:ABC"
[telegram.routing]
default_chat_id = "-100default"
EOF
cargo run -p sender -- --config /tmp/send.toml &
sleep 2
curl -sk -X POST https://127.0.0.1:8443/ingest \
  -H "authorization: Bearer secret" -H "content-type: application/json" \
  -d '{"routing_key":"x","subject":"hi","text":"t","datetime":"d"}' -o /dev/null -w "%{http_code}\n"
kill %1
```
Expected: HTTP `502` (TLS + auth + routing all worked; only the real Telegram call fails, proving the pipeline). A `401` would indicate auth misconfig; connection refused would indicate TLS bind failure.

- [ ] **Step 4: Commit**

```bash
git add crates/sender
git commit -m "feat(sender): wire TLS server, config, telegram, and router"
```

---

### Task 13: Deployment artifacts (configs, systemd, install script, Docker)

**Files:**
- Create: `deploy/receiver.toml.sample`
- Create: `deploy/sender.toml.sample`
- Create: `deploy/freepbx-tg-sender.service`
- Create: `deploy/freepbx-tg-drain.service`
- Create: `deploy/freepbx-tg-drain.timer`
- Create: `deploy/install-receiver.sh`
- Create: `deploy/Dockerfile.sender`
- Create: `DEPLOY.md`

**Interfaces:** none (operational artifacts). Config samples must match the structs from Tasks 2 and 7 exactly.

- [ ] **Step 1: Create `deploy/receiver.toml.sample`**

```toml
[sender]
url = "https://sender.example.com:8443/ingest"
token = "CHANGE-ME-shared-secret"
tls_ca_cert = "/etc/freepbx-tg/sender-ca.pem"
tls_insecure = false

[retry]
attempts = 3
backoff_ms = 500
spool_dir = "/var/spool/freepbx-tg"
```

- [ ] **Step 2: Create `deploy/sender.toml.sample`**

```toml
[server]
bind = "0.0.0.0:8443"
token = "CHANGE-ME-shared-secret"
tls_cert = "/etc/freepbx-tg/cert.pem"
tls_key = "/etc/freepbx-tg/key.pem"

[telegram]
bot_token = "CHANGE-ME-123456:ABC"
# proxy = "socks5://user:pass@host:1080"   # or http://, https://; omit for direct

[telegram.routing]
default_chat_id = "-1001234567890"
"ext1001@localhost" = "-1009999999999"

[audio]
ffmpeg_path = "ffmpeg"
```

- [ ] **Step 3: Create `deploy/freepbx-tg-sender.service`**

```ini
[Unit]
Description=FreePBX Telegram bridge - sender
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
ExecStart=/usr/local/bin/freepbx-tg-sender --config /etc/freepbx-tg/sender.toml
Restart=on-failure
RestartSec=5
DynamicUser=yes
StateDirectory=freepbx-tg

[Install]
WantedBy=multi-user.target
```

- [ ] **Step 4: Create `deploy/freepbx-tg-drain.service`**

```ini
[Unit]
Description=FreePBX Telegram bridge - drain spooled payloads

[Service]
Type=oneshot
# Feed /dev/null so the receiver drains spool then exits without new mail
ExecStart=/bin/sh -c '/usr/local/bin/freepbx-tg-receiver --config /etc/freepbx-tg/receiver.toml < /dev/null'
```

- [ ] **Step 5: Create `deploy/freepbx-tg-drain.timer`**

```ini
[Unit]
Description=Periodically drain FreePBX Telegram spool

[Timer]
OnBootSec=2min
OnUnitActiveSec=5min

[Install]
WantedBy=timers.target
```

- [ ] **Step 6: Create `deploy/install-receiver.sh`**

```bash
#!/usr/bin/env bash
set -euo pipefail

# Installs the receiver binary, config, spool dir, and drain timer on a FreePBX host.
# Run as root. Expects ./freepbx-tg-receiver next to this script.

BIN_SRC="$(dirname "$0")/freepbx-tg-receiver"
install -m 0755 "$BIN_SRC" /usr/local/bin/freepbx-tg-receiver

mkdir -p /etc/freepbx-tg
if [ ! -f /etc/freepbx-tg/receiver.toml ]; then
  install -m 0600 "$(dirname "$0")/receiver.toml.sample" /etc/freepbx-tg/receiver.toml
  echo "Wrote /etc/freepbx-tg/receiver.toml — edit it (url, token, tls_ca_cert)."
fi

mkdir -p /var/spool/freepbx-tg
chmod 0700 /var/spool/freepbx-tg

install -m 0644 "$(dirname "$0")/freepbx-tg-drain.service" /etc/systemd/system/
install -m 0644 "$(dirname "$0")/freepbx-tg-drain.timer" /etc/systemd/system/
systemctl daemon-reload
systemctl enable --now freepbx-tg-drain.timer

echo
echo "Next steps (manual):"
echo "  1. Add the alias to /etc/aliases:"
echo '       tgbot: "|/usr/local/bin/freepbx-tg-receiver"'
echo "     then run: newaliases"
echo "  2. Point each extension's notification email at tgbot@localhost"
echo "     (or per-extension aliases ext1001@localhost, etc.)"
echo "  3. Copy the sender's self-signed CA to /etc/freepbx-tg/sender-ca.pem"
```

- [ ] **Step 7: Create `deploy/Dockerfile.sender`**

```dockerfile
FROM rust:1-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release -p sender

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ffmpeg ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/freepbx-tg-sender /usr/local/bin/freepbx-tg-sender
EXPOSE 8443
ENTRYPOINT ["/usr/local/bin/freepbx-tg-sender", "--config", "/etc/freepbx-tg/sender.toml"]
```

- [ ] **Step 8: Create `DEPLOY.md`**

````markdown
# Deployment Guide

Two binaries: **receiver** (on the FreePBX host) and **sender** (anywhere — systemd or Docker).

## 1. Generate the shared secret and TLS cert (on the sender host)

```bash
mkdir -p /etc/freepbx-tg
openssl req -x509 -newkey rsa:2048 -nodes \
  -keyout /etc/freepbx-tg/key.pem -out /etc/freepbx-tg/cert.pem \
  -days 3650 -subj "/CN=sender.example.com"
chmod 0600 /etc/freepbx-tg/*.pem
# Copy cert.pem to the FreePBX host as /etc/freepbx-tg/sender-ca.pem (the receiver pins it).
```

Pick one shared token and put the same value in both configs (`token` field), or set
`SENDER_TOKEN` in both environments.

## 2. Sender — systemd

```bash
install -m 0755 freepbx-tg-sender /usr/local/bin/
install -m 0600 deploy/sender.toml.sample /etc/freepbx-tg/sender.toml   # then edit
install -m 0644 deploy/freepbx-tg-sender.service /etc/systemd/system/
systemctl daemon-reload && systemctl enable --now freepbx-tg-sender
```

## 2b. Sender — Docker (alternative)

```bash
docker run -d --name freepbx-tg-sender -p 8443:8443 \
  -v /etc/freepbx-tg:/etc/freepbx-tg:ro \
  -e SENDER_TOKEN=... -e BOT_TOKEN=... \
  ghcr.io/<owner>/freepbx-tg-sender:latest
```

## 3. Receiver — FreePBX host

```bash
sudo ./deploy/install-receiver.sh   # installs binary, config, spool, drain timer
# Edit /etc/freepbx-tg/receiver.toml: url, token, tls_ca_cert
```

Then wire FreePBX mail into the receiver:

1. `/etc/aliases`: `tgbot: "|/usr/local/bin/freepbx-tg-receiver"` → run `newaliases`.
   (Optionally fan out to a human: `tgbot: "|/usr/local/bin/freepbx-tg-receiver", you@example.com`.)
2. For per-extension routing, add one alias per extension (all piping to the same binary)
   and set each extension's notification email accordingly:
   `ext1001@localhost`, `ext1002@localhost`, …
3. In FreePBX, set each extension's **voicemail** email and **Missed Call Notification**
   email to the matching alias address.

## 4. Telegram proxy (optional)

Uncomment `proxy` in `sender.toml`. Scheme selects the type: `http://`, `https://`,
or `socks5://[user:pass@]host:port`.

## 5. Verify end-to-end

- Leave a test voicemail → expect a Telegram voice message in the mapped chat.
- Place an unanswered call → expect a Telegram text message.
- Stop the sender, leave a voicemail, confirm a file appears in `/var/spool/freepbx-tg`,
  restart the sender, and confirm the drain timer delivers it within ~5 minutes.
````

- [ ] **Step 9: Make the install script executable and verify samples parse**

Run:
```bash
chmod +x deploy/install-receiver.sh
# sanity-check the sample configs deserialize against the real structs
cargo test -p receiver config:: && cargo test -p sender config::
```
Expected: PASS (config tests still green; samples mirror them).

- [ ] **Step 10: Commit**

```bash
git add deploy DEPLOY.md
git commit -m "docs(deploy): configs, systemd units, install script, Dockerfile, guide"
```

---

### Task 14: CI — release binaries + GHCR image

**Files:**
- Create: `.github/workflows/ci.yml`
- Create: `.github/workflows/release.yml`

**Interfaces:** none (CI).

- [ ] **Step 1: Create `.github/workflows/ci.yml`**

```yaml
name: CI
on:
  push:
    branches: [master]
  pull_request:

jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: dtolnay/rust-toolchain@stable
        with:
          components: clippy, rustfmt
      - run: cargo fmt --all -- --check
      - run: cargo clippy --workspace --all-targets -- -D warnings
      - run: cargo test --workspace
```

- [ ] **Step 2: Create `.github/workflows/release.yml`**

```yaml
name: Release
on:
  push:
    tags: ["v*"]

permissions:
  contents: write
  packages: write

jobs:
  binaries:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: dtolnay/rust-toolchain@stable
        with:
          targets: x86_64-unknown-linux-musl
      - run: sudo apt-get update && sudo apt-get install -y musl-tools
      - run: cargo build --release --target x86_64-unknown-linux-musl -p receiver -p sender
      - name: Package
        run: |
          mkdir -p dist
          cp target/x86_64-unknown-linux-musl/release/freepbx-tg-receiver dist/
          cp target/x86_64-unknown-linux-musl/release/freepbx-tg-sender dist/
      - uses: softprops/action-gh-release@v2
        with:
          files: dist/*

  docker-sender:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: docker/login-action@v3
        with:
          registry: ghcr.io
          username: ${{ github.actor }}
          password: ${{ secrets.GITHUB_TOKEN }}
      - uses: docker/build-push-action@v6
        with:
          context: .
          file: deploy/Dockerfile.sender
          push: true
          tags: |
            ghcr.io/${{ github.repository_owner }}/freepbx-tg-sender:latest
            ghcr.io/${{ github.repository_owner }}/freepbx-tg-sender:${{ github.ref_name }}
```

- [ ] **Step 3: Validate workflow YAML locally**

Run: `python3 -c "import yaml,sys; [yaml.safe_load(open(f)) for f in ['.github/workflows/ci.yml','.github/workflows/release.yml']]; print('yaml ok')"`
Expected: `yaml ok`

- [ ] **Step 4: Commit**

```bash
git add .github
git commit -m "ci: test workflow + release (musl binaries, GHCR sender image)"
```

---

## Self-Review Notes

- **Spec coverage:** two binaries (Tasks 1–12); forward all emails / classify by attachment (Task 3 + Task 11); HTTPS + bearer + self-signed pin (Tasks 5, 11, 12); retry+spool+drain (Tasks 4, 6, 13 timer); transcode + fallback (Task 9, 11); proxy http/https/socks5 (Tasks 7, 10); per-binary TOML (Tasks 2, 7); recipient routing (Task 8, 11); env secret overrides (Tasks 2, 7); packaging — musl binaries + GitHub Releases + GHCR image + install script + DEPLOY.md (Tasks 13, 14). All spec sections map to a task.
- **Type consistency:** `Payload`/`AudioAttachment` fields identical across common/receiver/sender; `Routing::resolve`, `Telegram::{new,with_api_base,send_message,send_voice,send_audio}`, `audio::{PreparedAudio,prepare}`, `server::{AppState,router}` names used consistently by their consumers.
- **Note on integration tests:** they pull sibling `src/*.rs` modules via `#[path = ...]` so a flat module tree is reused without a `lib.rs`. If a future task adds a `lib.rs`, switch the integration tests to import the crate instead.
```
