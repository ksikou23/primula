#!/bin/sh
set -e
if [ -d /run/systemd/system ]; then
  systemctl daemon-reload || true
fi
# Purging also removes the relay's devices and settings, which removal keeps.
if [ "$1" = "purge" ]; then
  rm -rf /etc/primula-relay /var/lib/primula-relay /var/lib/private/primula-relay
  echo "Tailscale Serve may still forward to the relay: check with 'tailscale serve status', and turn it off with 'sudo tailscale serve --https=443 off' (or the HTTPS port given to setup)."
fi
