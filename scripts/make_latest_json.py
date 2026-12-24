#!/usr/bin/env python3
"""Generate a Tauri updater `latest.json` from collected release artifacts.

Usage:
  python3 scripts/make_latest_json.py \
      --dist dist --version 1.0.0 --repo nickzltk/barlo-client \
      --tag v1.0.0 --out dist/latest.json

The script looks for the Windows NSIS installer (`*-setup.exe`), Linux
AppImage (`*.AppImage`) and Debian package (`*.deb`) plus their `.sig` files.
Every installer found must have a matching signature; otherwise the script
fails so a release can never ship an unsigned updater entry.
"""

from __future__ import annotations

import argparse
import json
import sys
from datetime import datetime, timezone
from pathlib import Path
from typing import Dict, List, Optional, Tuple
from urllib.parse import quote


class ManifestError(RuntimeError):
    pass


def _sig_path(path: Path) -> Path:
    return Path(str(path) + ".sig")


def _find_artifacts(dist: Path, suffixes: Tuple[str, ...]) -> List[Path]:
    if not dist.is_dir():
        raise ManifestError(f"artifact directory not found: {dist}")
    found = [
        p
        for p in sorted(dist.iterdir())
        if p.is_file()
        and any(p.name.endswith(suffix) for suffix in suffixes)
        # Tauri's Linux AppImage bundler leaves helper tools alongside the app.
        and not p.name.lower().startswith("linuxdeploy")
    ]
    return found


def _pick_single(dist: Path, suffixes: Tuple[str, ...], label: str) -> Optional[Path]:
    found = _find_artifacts(dist, suffixes)
    if not found:
        return None
    if len(found) > 1:
        names = ", ".join(p.name for p in found)
        raise ManifestError(f"multiple {label} artifacts found: {names}")
    return found[0]


def _entry(path: Path, dist: Path, repo: str, tag: str) -> Dict[str, str]:
    if any(ch.isspace() for ch in path.name):
        raise ManifestError(
            f"artifact filename contains whitespace ({path.name!r}); "
            "rename artifacts (GitHub upload rewrites spaces) before generating latest.json"
        )
    sig = _sig_path(path)
    if not sig.is_file():
        raise ManifestError(
            f"missing signature for {path.name}: expected {sig.name}"
        )
    signature = sig.read_text(encoding="utf-8").strip()
    if not signature:
        raise ManifestError(f"empty signature file: {sig}")
    asset_name = path.name
    url = f"https://github.com/{repo}/releases/download/{tag}/{quote(asset_name, safe='')}"
    return {"url": url, "signature": signature}


def build_manifest(
    dist: Path,
    version: str,
    tag: Optional[str] = None,
    repo: str = "nickzltk/barlo-client",
    notes: Optional[str] = None,
    pub_date: Optional[str] = None,
) -> Dict:
    version_clean = version.lstrip("v")
    if not version_clean:
        raise ManifestError("version must not be empty")
    tag = tag or f"v{version_clean}"
    dist = Path(dist)

    platforms: Dict[str, Dict[str, str]] = {}

    nsis = _pick_single(dist, ("-setup.exe",), "Windows NSIS")
    if nsis:
        entry = _entry(nsis, dist, repo, tag)
        platforms["windows-x86_64"] = entry
        platforms["windows-x86_64-nsis"] = entry

    appimage = _pick_single(dist, (".AppImage",), "Linux AppImage")
    if appimage:
        entry = _entry(appimage, dist, repo, tag)
        platforms["linux-x86_64-appimage"] = entry
        # Fallback for builds whose runtime bundle type is unavailable.
        platforms["linux-x86_64"] = entry

    deb = _pick_single(dist, (".deb",), "Linux .deb")
    if deb:
        platforms["linux-x86_64-deb"] = _entry(deb, dist, repo, tag)

    if not platforms:
        raise ManifestError(
            f"no installers found in {dist} (expected *-setup.exe, *.AppImage or *.deb)"
        )

    return {
        "version": version_clean,
        "notes": notes if notes is not None else f"Barlo Client v{version_clean}",
        "pub_date": pub_date
        or datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "platforms": platforms,
    }


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dist", required=True, type=Path)
    parser.add_argument("--version", required=True)
    parser.add_argument("--tag", default=None)
    parser.add_argument("--repo", default="nickzltk/barlo-client")
    parser.add_argument("--notes", default=None)
    parser.add_argument("--notes-file", type=Path, default=None)
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args(argv)

    notes = args.notes
    if args.notes_file is not None:
        notes = args.notes_file.read_text(encoding="utf-8").strip()
    try:
        manifest = build_manifest(
            dist=args.dist,
            version=args.version,
            tag=args.tag,
            repo=args.repo,
            notes=notes,
        )
    except ManifestError as exc:
        print(f"make_latest_json: {exc}", file=sys.stderr)
        return 1
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    print(f"Wrote {args.out} ({', '.join(sorted(manifest['platforms']))})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
