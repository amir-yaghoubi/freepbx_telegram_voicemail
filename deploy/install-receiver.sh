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
