# Deployment Guide

Two binaries: **receiver** (on the FreePBX host) and **sender** (anywhere — systemd or Docker).

## 1. Generate the shared secret and TLS cert (on the sender host)

```bash
mkdir -p /etc/freepbx-tg
openssl req -x509 -newkey rsa:2048 -nodes \
  -keyout /etc/freepbx-tg/key.pem -out /etc/freepbx-tg/cert.pem \
  -days 3650 -subj "/CN=sender.example.com" \
  -addext "subjectAltName=DNS:sender.example.com,IP:127.0.0.1"
chmod 0600 /etc/freepbx-tg/*.pem
# Copy cert.pem to the FreePBX host as /etc/freepbx-tg/sender-ca.pem (the receiver pins it).
```

> **The `subjectAltName` (SAN) is REQUIRED.** The sender uses rustls 0.23, which
> rejects legacy CN-only (X.509 v1) certificates with `UnsupportedCertVersion`.
> Set the SAN to the host the receiver will connect to — the DNS name in the
> receiver's `url`, and/or the IP. A cert generated without `-addext
> "subjectAltName=..."` will be refused at startup. The receiver pins this exact
> cert via `tls_ca_cert`, so a self-signed cert needs no public CA.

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

Then wire FreePBX mail into the receiver. Both voicemail emails (with the WAV
attachment) and Missed Call Notification emails are delivered through the same
Postfix path, so a single alias pipe captures everything:

1. `/etc/aliases`: `tgbot: "|/usr/local/bin/freepbx-tg-receiver"` → run `newaliases`.
   (Optionally fan out to a human too: `tgbot: "|/usr/local/bin/freepbx-tg-receiver", you@example.com`.)
2. For per-extension routing, add one alias per extension (all piping to the same
   binary) and set each extension's notification email accordingly:
   `ext1001@localhost`, `ext1002@localhost`, … then map each address to a chat_id
   in `sender.toml` under `[telegram.routing]`. Unmapped recipients fall back to
   `default_chat_id`.
3. In FreePBX, set each extension's **voicemail** email and **Missed Call
   Notification** email to the matching alias address.

## 4. Telegram proxy (optional)

Uncomment `proxy` in `sender.toml`. Scheme selects the type: `http://`, `https://`,
or `socks5://[user:pass@]host:port`.

## 5. Verify end-to-end

- Leave a test voicemail → expect a Telegram voice message in the mapped chat.
- Place an unanswered call → expect a Telegram text message.
- Stop the sender, leave a voicemail, confirm a file appears in `/var/spool/freepbx-tg`,
  restart the sender, and confirm the drain timer delivers it within ~5 minutes.
