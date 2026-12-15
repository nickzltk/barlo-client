#!/usr/bin/env bash
# Generate the Tauri updater signing keypair (Phase 2 / signed releases).
# The private key must stay out of git; keep it in a password manager and add
# it to GitHub Actions secrets as TAURI_SIGNING_PRIVATE_KEY (plus
# TAURI_SIGNING_PRIVATE_KEY_PASSWORD if you set a password).
set -euo pipefail

OUT="${1:-$HOME/.tauri/barlo-updater.key}"
mkdir -p "$(dirname "$OUT")"

if ! command -v tauri >/dev/null 2>&1; then
  cat >&2 <<'EOF'
Tauri CLI not found. Install it first:
  cargo install tauri-cli --version '^2' --locked
or
  npm install -g @tauri-apps/cli@^2
EOF
  exit 1
fi

if [ -e "$OUT" ]; then
  echo "Refusing to overwrite existing key: $OUT" >&2
  exit 1
fi

tauri signer generate --write-keys "$OUT"
echo
echo "Wrote $OUT and $OUT.pub"
echo "Next steps:"
echo "  1. Put the private key file contents into GitHub secret TAURI_SIGNING_PRIVATE_KEY."
echo "  2. Put the public key into src-tauri/tauri.conf.json -> plugins.updater.pubkey."
echo "  3. Never commit the private key or its password."
