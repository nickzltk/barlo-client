#!/bin/sh
# Debian prerm hook: remove Barlo data + Client Bridge Mod on package removal.
# Never runs cleanup on upgrades (only `remove`/`purge`).
set -e

cleanup_user() {
  user="$1"
  home="$2"
  [ -n "$home" ] && [ -d "$home" ] || return 0
  data="$home/.local/share/com.nickzltk.barlo-client"
  if [ -x /usr/bin/barlo-client ]; then
    if command -v runuser >/dev/null 2>&1; then
      runuser -u "$user" -- env HOME="$home" XDG_DATA_HOME="$home/.local/share" \
        /usr/bin/barlo-client --uninstall-cleanup >/dev/null 2>&1 || true
    elif command -v su >/dev/null 2>&1; then
      su -s /bin/sh "$user" -c "HOME='$home' XDG_DATA_HOME='$home/.local/share' /usr/bin/barlo-client --uninstall-cleanup" >/dev/null 2>&1 || true
    fi
  fi
  # Fallback: remove the app data dir if headless cleanup could not run.
  if [ -d "$data" ]; then
    rm -rf "$data" || true
  fi
}

case "$1" in
  remove|purge)
    if [ -n "${SUDO_USER:-}" ]; then
      home="$(getent passwd "$SUDO_USER" 2>/dev/null | cut -d: -f6)"
      cleanup_user "$SUDO_USER" "$home"
    fi
    if command -v getent >/dev/null 2>&1; then
      getent passwd 2>/dev/null | while IFS=: read -r name _ uid _ _ home _; do
        case "$uid" in ''|*[!0-9]*) continue ;; esac
        [ "$uid" -ge 1000 ] && [ "$uid" -lt 60000 ] || continue
        [ -d "$home/.local/share/com.nickzltk.barlo-client" ] || continue
        cleanup_user "$name" "$home"
      done
    fi
    if [ -n "${HOME:-}" ] && [ "$HOME" != "/root" ]; then
      cleanup_user "$(id -un)" "$HOME"
    fi
    ;;
esac
exit 0
