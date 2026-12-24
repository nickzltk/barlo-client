#!/bin/sh
# Debian postrm hook: final fallback removal of Barlo app data on remove/purge.
# Never runs on upgrades.
set -e

remove_user_data() {
  home="$1"
  [ -n "$home" ] && [ -d "$home" ] || return 0
  rm -rf "$home/.local/share/com.nickzltk.barlo-client" || true
}

case "$1" in
  remove|purge)
    if [ -n "${SUDO_USER:-}" ]; then
      home="$(getent passwd "$SUDO_USER" 2>/dev/null | cut -d: -f6)"
      remove_user_data "$home"
    fi
    if command -v getent >/dev/null 2>&1; then
      getent passwd 2>/dev/null | while IFS=: read -r _ _ uid _ _ home _; do
        case "$uid" in ''|*[!0-9]*) continue ;; esac
        [ "$uid" -ge 1000 ] && [ "$uid" -lt 60000 ] || continue
        remove_user_data "$home"
      done
    fi
    if [ -n "${HOME:-}" ] && [ "$HOME" != "/root" ]; then
      remove_user_data "$HOME"
    fi
    ;;
esac
exit 0
