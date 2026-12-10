#!/bin/sh
set -e
# Debian passes "remove" and RPM passes 0 when the package goes away rather than being upgraded.
case "$1" in
  remove | 0)
    if [ -d /run/systemd/system ]; then
      systemctl disable --now primula-relay.service || true
    fi
    ;;
esac
