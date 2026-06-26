# FreePBX → Telegram Bridge: Rust Modernization Design

**Date:** 2026-06-26
**Status:** Approved (design phase)

## Summary

Rewrite the existing Python FreePBX-to-Telegram voicemail bridge in Rust as two
binaries in a single Cargo workspace. The bridge forwards **every email** FreePBX
delivers (voicemails with audio attachments, missed-call notifications, and any
other notification email) into Telegram. A voicemail's audio attachment is sent as
a Telegram voice message; emails without audio are sent as text.

The two binaries can run on separate hosts:

- **receiver** — short-lived CLI on the FreePBX host, invoked per-email via a
  Postfix alias pipe (stdin).
- **sender** — long-lived service (systemd or Docker), holds the Telegram bot
  connection and routing config; may run on a different server.

## Goals

- Replace the Python implementation with Rust.
- Keep the two-component (two-binary) split; allow the sender on a separate host.
- Forward all FreePBX notification emails to Telegram (voicemail + missed calls
  fall out of "forward every email" for free).
- Telegram bot supports http / https / socks5 proxy via config.
- Separate config file per binary (TOML).
- Easy deployment with a written guide; static binaries, GitHub Releases, and a
  Docker image for the sender on GHCR.

## Non-goals

- No SMTP server, IMAP polling, or AMI/dialplan integration. All ingestion is via
  the existing FreePBX/Postfix email path.
- No template/body parsing to classify message types. Classification is implicit:
  audio attachment present → voice message; otherwise → text.
- No message broker / queue. Reliability is handled by retry + on-disk spool.

## Architecture

Single Cargo workspace, two binary crates plus a shared library crate:

```
freepbx-telegram/
├── crates/
│   ├── common/        # shared Payload type + serde models (the contract)
│   ├── receiver/      # binary: freepbx-tg-receiver
│   └── sender/        # binary: freepbx-tg-sender
```

Boundary: the **receiver** knows email & FreePBX; the **sender** knows Telegram.
They share only the `Payload` contract in `common`.

### receiver (FreePBX host, short-lived CLI)

Invoked once per email via a Postfix alias pipe:

```
tgbot: "|/opt/telegram_voicemailbot/freepbx-tg-receiver"
```

(or per-extension aliases — see Routing). Per invocation it:

1. Drains any previously spooled payloads (best-effort, before handling new mail).
2. Reads the raw RFC822 email from **stdin**.
3. Parses it with `mail-parser`: extracts `To` recipient, subject, text body, and
   any audio attachment(s).
4. Builds a `Payload` and **POSTs it over HTTPS** to the sender with a bearer
   token, trusting a pinned/self-signed cert.
5. On failure: retry with backoff; if still failing, write the payload to the
   spool directory so it is not lost.

### sender (any host, long-lived service)

1. Exposes an HTTPS endpoint (TLS, bearer-token auth) that accepts `Payload`s.
2. Resolves recipient address → `chat_id` from config (default fallback).
3. Sends the subject + body as a text message.
4. If the payload has an audio attachment: transcode WAV → OGG/Opus via ffmpeg
   and `sendVoice`; if ffmpeg is missing or fails, fall back to `sendAudio` with
   the original WAV.
5. Reaches `api.telegram.org` directly or through an http/https/socks5 proxy from
   config.

## Data flow

**Voicemail (email with WAV attachment):**

```
Caller leaves VM → Asterisk voicemail-to-email (WAV attached)
  → Postfix → alias pipe → freepbx-tg-receiver (stdin)
  → parse: To, subject, body, WAV
  → HTTPS POST Payload{routing_key, subject, text, datetime, audio} → sender
  → sender maps recipient → chat_id → ffmpeg WAV→OGG/Opus → Telegram sendVoice
```

**Missed call / other notification (email, no attachment):**

```
Unanswered call → FreePBX Missed Call Notification (templated email)
  → Postfix → alias pipe → freepbx-tg-receiver (stdin)
  → parse: To, subject, body
  → HTTPS POST Payload{routing_key, subject, text, datetime} → sender
  → sender maps recipient → chat_id → Telegram sendMessage (subject + body)
```

## The Payload contract (JSON over HTTPS)

```jsonc
{
  "routing_key": "ext1001@localhost",  // the email To/recipient; used for chat routing
  "subject": "New voicemail from ...",
  "text": "rendered email body",
  "datetime": "2026-06-26T11:39:00Z",  // RFC3339
  "audio": {                            // omitted when the email has no audio attachment
    "format": "wav",
    "data_b64": "..."                   // base64-encoded audio bytes
  }
}
```

Notes:

- No `kind` field. The presence/absence of `audio` is the only distinction the
  sender needs.
- `text` is always populated so the sender can always produce a message.
- Audio is base64 in the JSON body (voicemails are small — typically a few hundred
  KB). Multipart streaming was considered and deferred; base64-in-JSON keeps a
  single clean schema.

## Routing

Route by the email's recipient address. Each FreePBX extension's notification
email is pointed at a distinct local alias (all piping to the same binary), and the
sender maps recipient address → `chat_id` with a default fallback. No body parsing.

Single-chat operation is just one alias plus `default_chat_id`.

## Configuration

One TOML file per binary. Files are root-owned, mode `0600`. Secrets may be
overridden by environment variables (`SENDER_TOKEN`, `BOT_TOKEN`) for Docker /
secret managers.

### receiver.toml (FreePBX host)

```toml
[sender]
url = "https://sender.example.com:8443/ingest"
token = "shared-secret-bearer-token"          # must match sender
tls_ca_cert = "/etc/freepbx-tg/sender-ca.pem" # optional: pin self-signed cert
tls_insecure = false                          # last-resort escape hatch

[retry]
attempts = 3
backoff_ms = 500
spool_dir = "/var/spool/freepbx-tg"
```

### sender.toml (sender host / container)

```toml
[server]
bind = "0.0.0.0:8443"
token = "shared-secret-bearer-token"          # must match receiver
tls_cert = "/etc/freepbx-tg/cert.pem"         # self-signed ok
tls_key  = "/etc/freepbx-tg/key.pem"

[telegram]
bot_token = "12345:ABC..."
proxy = "socks5://user:pass@host:1080"        # or http://, https://; omit for direct

[telegram.routing]
default_chat_id = "-1001234567890"
"ext1001@localhost" = "-1009999999999"
"ext1002@localhost" = "111222333"

[audio]
ffmpeg_path = "ffmpeg"                         # fallback to WAV if missing/fails
```

Decisions:

- Symmetric bearer token on both sides.
- TLS via self-signed cert pinned by the receiver (`tls_ca_cert`); `tls_insecure`
  is an explicit, documented escape hatch.
- Proxy is a single URL whose scheme (`http`/`https`/`socks5`) selects the proxy
  type — `reqwest` supports all three natively.

## Error handling

**receiver**

- Unparseable email → log to stderr + exit non-zero (Postfix records it); never
  crash mid-pipe.
- Sender unreachable → retry with backoff → spool to disk. Each run drains the
  spool first; a systemd timer / cron drains periodically as a backstop.

**sender**

- Bad/missing token → 401; malformed payload → 400.
- Telegram transient errors (429/5xx) → retry honoring `retry-after`; permanent
  errors → log.
- ffmpeg missing/fails → fall back to WAV via `sendAudio`, log a warning.

## Security

- Shared bearer token in both directions, required on every request.
- TLS between receiver and sender; self-signed cert pinned via `tls_ca_cert`.
- Strict serde JSON only — no `pickle`/unsafe deserialization (the original
  implementation's main risk).
- Config files root-owned `0600`; env-var overrides for secrets in containers.

## Testing

- **common**: unit tests for `Payload` (de)serialization round-trips.
- **receiver**: table-driven tests parsing sample `.eml` fixtures (voicemail with
  WAV, missed-call no-attachment, awkward MIME); spool write/drain logic.
- **sender**: routing resolution (mapped + fallback); token auth (401/400);
  ffmpeg transcode path including the graceful-fallback case; Telegram HTTP client
  mocked.
- One integration test: receiver → local test HTTPS server asserting the POSTed
  payload contents.

## Deployment

**Artifacts**

- `freepbx-tg-receiver`: static musl binary + `install.sh` (installs binary,
  sample `receiver.toml`, Postfix alias snippet, spool dir, drain systemd timer).
- `freepbx-tg-sender`: static musl binary + systemd unit + sample `sender.toml`;
  **and** a Docker image published to GHCR.
- GitHub Releases publishes both binaries; CI builds and pushes the sender Docker
  image.

**DEPLOY.md** covers, step by step:

1. FreePBX: set extension notification email(s) to the alias address(es).
2. Postfix: add the alias pipe(s) to `/etc/aliases`, run `newaliases`.
3. Generate the self-signed cert/key pair; distribute the CA cert to the receiver.
4. Set the shared token on both sides.
5. Run the sender (systemd unit or `docker run`), configure proxy if needed.
6. Install the receiver binary + config + drain timer on the FreePBX host.
7. Verify end-to-end with a test voicemail and a test missed call.

## Open questions / future work

- Multipart audio streaming instead of base64 (deferred; revisit only if large
  attachments become a problem).
- Optional human-email fan-out (`tgbot: "|/opt/.../receiver", you@example.com`) to
  keep delivering email to a person in addition to Telegram.
```
