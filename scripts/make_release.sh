#!/usr/bin/env bash
# Collect built installers into dist/, generate SHA-256 checksums and (when
# the updater signing key is configured) an updater manifest placeholder.
#
# Usage: scripts/make_release.sh v0.1.0
# Build first with:  tauri build   (on each platform)
set -euo pipefail

VERSION="${1:?usage: scripts/make_release.sh v0.1.0}"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DIST="$ROOT/dist"
mkdir -p "$DIST"

echo "Collecting installers into $DIST ..."
find "$ROOT/target" -path '*release/bundle/*' -type f \
  \( -name '*.exe' -o -name '*.msi' -o -name '*.dmg' -o -name '*.deb' -o -name '*.AppImage' -o -name '*.rpm' \) \
  -exec cp -n {} "$DIST/" \; 2>/dev/null || true

shopt -s nullglob
files=("$DIST"/*)
if [ ${#files[@]} -eq 0 ]; then
  echo "No installers found under target/*/release/bundle — run 'tauri build' first." >&2
  exit 1
fi

# Normalize spaces (GitHub release upload rewrites them) before checksums and
# latest.json generation.
for f in "$DIST"/*; do
  base="$(basename "$f")"
  case "$base" in
    *" "*)
      new="${base// /_}"
      mv -- "$f" "$DIST/$new"
      ;;
  esac
done

( cd "$DIST" && for f in *; do
    case "$f" in *.sha256|SHA256SUMS|latest.json) continue;; esac
    if command -v sha256sum >/dev/null 2>&1; then
      sha256sum "$f" > "$f.sha256"
    else
      shasum -a 256 "$f" > "$f.sha256"
    fi
  done )

echo "Wrote checksums to $DIST."
echo "Release version: $VERSION"

shopt -s nullglob
sigs=("$DIST"/*.sig)
shopt -u nullglob
if [ ${#sigs[@]} -gt 0 ] && command -v python3 >/dev/null 2>&1; then
  python3 "$ROOT/scripts/make_latest_json.py" \
    --dist "$DIST" \
    --version "${VERSION#v}" \
    --tag "$VERSION" \
    --out "$DIST/latest.json"
else
  echo
  echo "Updater note: no *.sig files found in $DIST, so latest.json was not generated."
  echo "Set TAURI_SIGNING_PRIVATE_KEY and build with 'tauri build' (see release.yml)"
  echo "to produce signed updater artifacts before publishing."
fi
echo
echo "Never ship a 'disable Gatekeeper/SmartScreen via terminal' workaround —"
echo "unsigned first-launch uses GUI-only steps."
