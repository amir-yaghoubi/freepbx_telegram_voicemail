# FreePBX → Telegram Bridge

Get your Asterisk/FreePBX **voicemails** and **missed-call notifications** delivered
straight to Telegram instead of (or in addition to) email. Voicemails arrive as
playable Telegram voice messages; missed calls arrive as text.

This is a Rust rewrite of the original Python project — two small, separately
deployable binaries instead of one host-bound script.

## How it works

FreePBX already turns both voicemails and missed-call notifications into emails.
This project hooks into that existing mail path: a tiny **receiver** runs on the
FreePBX host (fed each email via a Postfix alias pipe), and forwards everything to
a long-lived **sender** service that talks to the Telegram Bot API. The two halves
communicate over authenticated HTTPS and can run on different servers.

```
Caller leaves VM / call goes unanswered
        │  (FreePBX voicemail-to-email / Missed Call Notification)
        ▼
   Postfix  ──alias pipe──▶  freepbx-tg-receiver        (FreePBX host)
                                  │  parse email → Payload (JSON)
                                  │  HTTPS POST, Bearer token, pinned TLS
                                  ▼
                            freepbx-tg-sender            (any host: systemd or Docker)
                                  │  route recipient → chat_id
                                  │  WAV → OGG/Opus (ffmpeg)
                                  ▼
                              Telegram Bot API  ──▶  your chat(s)
```

Classification is implicit: an email **with an audio attachment** becomes a voice
message; an email **without one** becomes a text message. No fragile template
parsing.

## Features

- **Voicemail → Telegram voice message** — WAV transcoded to OGG/Opus via `ffmpeg`,
  with automatic fallback to sending the original WAV if `ffmpeg` is missing or fails.
- **Missed-call → Telegram text message** — uses FreePBX's Missed Call Notification
  emails; no AMI or dialplan hooks required.
- **Two separately deployable binaries** — the sender can live on a different host
  from the PBX.
- **Per-extension routing** — map each extension's notification address to its own
  Telegram chat, with a default fallback.
- **Proxy support** — reach `api.telegram.org` through an `http`, `https`, or
  `socks5` proxy (scheme selects the type).
- **Reliable delivery** — the receiver retries with backoff and spools to disk if the
  sender is unreachable; a systemd timer drains the spool.
- **Secure transport** — HTTPS with a shared bearer token and a pinned self-signed
  certificate (no public CA needed between your own servers); strict JSON only.

## Architecture

A Cargo workspace with three crates:

| Crate | Binary | Role |
|-------|--------|------|
| `crates/common` | — | The shared `Payload` JSON contract (the interface between the two binaries). |
| `crates/receiver` | `freepbx-tg-receiver` | Short-lived CLI on the FreePBX host. Reads an email from **stdin**, parses it, POSTs to the sender, retries/spools on failure, drains the spool each run. |
| `crates/sender` | `freepbx-tg-sender` | Long-lived TLS HTTPS service. Authenticates, routes by recipient, transcodes audio, and calls the Telegram Bot API (optionally via proxy). |

## Installation

See **[DEPLOY.md](DEPLOY.md)** for the full step-by-step guide. In short:

1. **Sender** — generate a self-signed TLS cert (with a `subjectAltName`; rustls
   requires it), pick a shared token, then run via systemd or Docker:
   ```bash
   docker run -d --name freepbx-tg-sender -p 8443:8443 \
     -v /etc/freepbx-tg:/etc/freepbx-tg:ro \
     -e SENDER_TOKEN=... -e BOT_TOKEN=... \
     ghcr.io/<owner>/freepbx-tg-sender:latest
   ```
2. **Receiver** — install on the FreePBX host (binary, config, spool dir, drain timer):
   ```bash
   sudo ./deploy/install-receiver.sh
   ```
   Then add a Postfix alias that pipes mail to the binary and point each extension's
   voicemail / missed-call notification email at it:
   ```
   tgbot: "|/usr/local/bin/freepbx-tg-receiver"
   ```
   (`newaliases` afterwards.)

Prebuilt static (musl) binaries and the sender Docker image are published from
[GitHub Releases](../../releases) and GHCR on each tagged release.

## Configuration

One TOML file per binary (defaults under `/etc/freepbx-tg/`). The `token` /
`bot_token` secrets can be overridden with the `SENDER_TOKEN` / `BOT_TOKEN`
environment variables. Samples live in [`deploy/`](deploy/).

**`receiver.toml`**
```toml
[sender]
url = "https://sender.example.com:8443/ingest"
token = "shared-secret"
tls_ca_cert = "/etc/freepbx-tg/sender-ca.pem"   # pin the sender's self-signed cert
tls_insecure = false

[retry]
attempts = 3
backoff_ms = 500
spool_dir = "/var/spool/freepbx-tg"
```

**`sender.toml`**
```toml
[server]
bind = "0.0.0.0:8443"
token = "shared-secret"
tls_cert = "/etc/freepbx-tg/cert.pem"
tls_key  = "/etc/freepbx-tg/key.pem"

[telegram]
bot_token = "123456:ABC..."
# proxy = "socks5://user:pass@host:1080"   # or http://, https://; omit for direct

[telegram.routing]
default_chat_id = "-1001234567890"
"ext1001@localhost" = "-1009999999999"      # recipient address → chat_id

[audio]
ffmpeg_path = "ffmpeg"
```

> Routing keys are matched against the email's recipient (lowercased `To` address);
> use lowercase addresses. Unmapped recipients fall back to `default_chat_id`.

## Building & development

Requires a recent Rust toolchain (edition 2021, MSRV 1.75). The sender needs
`ffmpeg` at runtime and `cmake` + a C compiler at build time (for the TLS stack).

```bash
cargo build --release            # both binaries → target/release/
cargo test --workspace           # run the full test suite
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

Run a single crate's tests, e.g.:
```bash
cargo test -p sender
```

CI (`.github/workflows/ci.yml`) runs fmt, clippy, and tests on every push/PR;
`release.yml` builds the musl binaries and the GHCR image on `v*` tags.

## Project layout

```
crates/
  common/     # Payload contract
  receiver/   # freepbx-tg-receiver
  sender/     # freepbx-tg-sender
deploy/       # sample configs, systemd units, install script, Dockerfile
DEPLOY.md     # deployment guide
docs/         # design spec & implementation plan
```

## License

MIT
