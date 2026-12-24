#!/usr/bin/env python3
"""Tests for scripts/make_latest_json.py (stdlib unittest only)."""

import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import make_latest_json as ml  # noqa: E402


class MakeLatestJsonTests(unittest.TestCase):
    def test_generates_windows_linux_entries_and_encoded_urls(self):
        with tempfile.TemporaryDirectory() as tmp:
            dist = Path(tmp)
            for name in [
                "Barlo_Client_1.2.3_x64-setup.exe",
                "Barlo_Client_1.2.3_amd64.AppImage",
                "Barlo_Client_1.2.3_amd64.deb",
            ]:
                (dist / name).write_bytes(b"artifact")
                Path(str(dist / name) + ".sig").write_text(f"sig-{name}\n")
            manifest = ml.build_manifest(
                dist,
                "v1.2.3",
                tag="v1.2.3",
                repo="nickzltk/barlo-client",
                notes="notes",
                pub_date="2026-01-01T00:00:00Z",
            )
            self.assertEqual(manifest["version"], "1.2.3")
            self.assertEqual(manifest["notes"], "notes")
            self.assertEqual(manifest["pub_date"], "2026-01-01T00:00:00Z")
            platforms = manifest["platforms"]
            self.assertEqual(
                set(platforms),
                {
                    "windows-x86_64",
                    "windows-x86_64-nsis",
                    "linux-x86_64",
                    "linux-x86_64-appimage",
                    "linux-x86_64-deb",
                },
            )
            self.assertEqual(
                platforms["windows-x86_64"],
                platforms["windows-x86_64-nsis"],
            )
            self.assertEqual(
                platforms["linux-x86_64"],
                platforms["linux-x86_64-appimage"],
            )
            win = platforms["windows-x86_64"]
            self.assertIn("Barlo_Client_1.2.3_x64-setup.exe", win["url"])
            self.assertTrue(win["url"].startswith(
                "https://github.com/nickzltk/barlo-client/releases/download/v1.2.3/"
            ))
            self.assertTrue(win["signature"].startswith("sig-Barlo_Client"))
            self.assertIn("linux-x86_64-deb", platforms)
            self.assertTrue(
                platforms["linux-x86_64-deb"]["url"].endswith(".deb")
            )

    def test_missing_signature_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            dist = Path(tmp)
            (dist / "Barlo_Client_1.0.0_x64-setup.exe").write_bytes(b"x")
            with self.assertRaises(ml.ManifestError):
                ml.build_manifest(dist, "1.0.0")

    def test_empty_signature_and_no_artifacts_fail(self):
        with tempfile.TemporaryDirectory() as tmp:
            dist = Path(tmp)
            (dist / "Barlo_Client_1.0.0_amd64.AppImage").write_bytes(b"x")
            Path(str(dist / "Barlo_Client_1.0.0_amd64.AppImage") + ".sig").write_text(" \n")
            with self.assertRaises(ml.ManifestError):
                ml.build_manifest(dist, "1.0.0")

        with tempfile.TemporaryDirectory() as tmp:
            with self.assertRaises(ml.ManifestError):
                ml.build_manifest(Path(tmp), "1.0.0")

    def test_ignores_linuxdeploy_helper_appimages(self):
        with tempfile.TemporaryDirectory() as tmp:
            dist = Path(tmp)
            app = "Barlo_Client_1.0.0_amd64.AppImage"
            (dist / app).write_bytes(b"app")
            (dist / f"{app}.sig").write_text("app-sig\n")
            for helper in [
                "linuxdeploy-07333c6-x86_64.AppImage",
                "linuxdeploy-plugin-appimage.AppImage",
            ]:
                (dist / helper).write_bytes(b"tool")
            manifest = ml.build_manifest(dist, "1.0.0")
            entry = manifest["platforms"]["linux-x86_64-appimage"]
            self.assertIn("Barlo_Client_1.0.0_amd64.AppImage", entry["url"])
            self.assertEqual(entry["signature"], "app-sig")

    def test_rejects_whitespace_in_artifact_filename(self):
        with tempfile.TemporaryDirectory() as tmp:
            dist = Path(tmp)
            app = "Barlo Client_1.0.0_amd64.AppImage"
            (dist / app).write_bytes(b"app")
            (dist / f"{app}.sig").write_text("app-sig\n")
            with self.assertRaises(ml.ManifestError):
                ml.build_manifest(dist, "1.0.0")

    def test_duplicate_artifact_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            dist = Path(tmp)
            for name in ["a-setup.exe", "b-setup.exe"]:
                (dist / name).write_bytes(b"x")
                Path(str(dist / name) + ".sig").write_text("sig\n")
            with self.assertRaises(ml.ManifestError):
                ml.build_manifest(dist, "1.0.0")


if __name__ == "__main__":
    unittest.main()
