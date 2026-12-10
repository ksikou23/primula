#!/bin/sh
set -e
if [ -d /run/systemd/system ]; then
  systemctl daemon-reload
  # An upgrade restarts a relay that is running; a new install waits for setup.
  systemctl try-restart primula-relay.service || true
fi
if [ ! -f /etc/primula-relay/relay.env ]; then
  echo "To start the relay, run: sudo primula-relay setup"
fi
