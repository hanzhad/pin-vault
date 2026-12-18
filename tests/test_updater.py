import contextlib
import hashlib
import importlib.util
import io
import json
import os
import pathlib
import tempfile
import unittest
from unittest import mock

ROOT = pathlib.Path(__file__).resolve().parents[1]
INSTALL_PY_PATH = ROOT / "scripts" / "install.py"
WIN_INSTALL_PS1 = ROOT / "windows" / "install.ps1"
WIN_UPDATE_PS1 = ROOT / "windows" / "pin-vault-update.ps1"
RELEASE_YML = ROOT / ".github" / "workflows" / "release.yml"


def load_install_module():
    spec = importlib.util.spec_from_file_location("pin_vault_install", INSTALL_PY_PATH)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


class UpdaterHelpersTest(unittest.TestCase):
    def test_parse_sha256sums_valid_and_invalid(self):
        mod = load_install_module()
        h1 = "a" * 64
        h2 = "B" * 64
        text = (
            f"{h1}  pin-vault-v0.4.0-x86_64-unknown-linux-musl.tar.gz\n"
            f"\n"
            f"{h2} *./pin-vault-v0.4.0-x86_64-pc-windows-msvc.zip\n"
        )
        parsed = mod.parse_sha256sums(text)
        self.assertEqual(
            parsed,
            {
                "pin-vault-v0.4.0-x86_64-unknown-linux-musl.tar.gz": h1,
                "pin-vault-v0.4.0-x86_64-pc-windows-msvc.zip": "b" * 64,
            },
        )
        with self.assertRaises(ValueError):
            mod.parse_sha256sums("not-a-valid-hash  file.zip\n")

    def test_verify_sha256_match_and_mismatch(self):
        mod = load_install_module()
        with tempfile.TemporaryDirectory() as tmpdir:
            sample = pathlib.Path(tmpdir) / "payload.bin"
            payload = b"pin-vault-release-archive-bytes"
            sample.write_bytes(payload)
            digest = hashlib.sha256(payload).hexdigest()

            self.assertTrue(mod.verify_sha256(sample, digest))
            self.assertTrue(mod.verify_sha256(sample, digest.upper()))
            self.assertFalse(mod.verify_sha256(sample, "0" * 64))
            self.assertFalse(mod.verify_sha256(sample, "short"))

    def test_is_newer_version_semver(self):
        mod = load_install_module()
        self.assertTrue(mod.is_newer_version("0.4.0", "v0.4.1"))
        self.assertTrue(mod.is_newer_version("v0.4.1", "0.5.0"))
        self.assertTrue(mod.is_newer_version("v0.9.9", "v1.0.0"))
        self.assertTrue(mod.is_newer_version("v1.0.0-rc.1", "v1.0.0"))
        self.assertFalse(mod.is_newer_version("v0.4.0", "0.4.0"))
        self.assertFalse(mod.is_newer_version("v0.5.0", "v0.4.9"))
        self.assertFalse(mod.is_newer_version("v1.0.0", "v1.0.0-rc.1"))

    def test_select_asset_name_platforms(self):
        mod = load_install_module()
        self.assertEqual(
            mod.select_asset_name("v0.5.0", system="Windows", machine="AMD64"),
            "pin-vault-v0.5.0-x86_64-pc-windows-msvc.zip",
        )
        self.assertEqual(
            mod.select_asset_name("v0.5.0", system="Darwin", machine="arm64"),
            "pin-vault-v0.5.0-aarch64-apple-darwin.tar.gz",
        )
        self.assertEqual(
            mod.select_asset_name("v0.5.0", system="Darwin", machine="x86_64"),
            "pin-vault-v0.5.0-x86_64-apple-darwin.tar.gz",
        )
        self.assertEqual(
            mod.select_asset_name("v0.5.0", system="Linux", machine="x86_64", with_gui=False),
            "pin-vault-v0.5.0-x86_64-unknown-linux-musl.tar.gz",
        )
        self.assertEqual(
            mod.select_asset_name("v0.5.0", system="Linux", machine="x86_64", with_gui=True),
            "pin-vault-v0.5.0-x86_64-unknown-linux-gnu.tar.gz",
        )
        self.assertEqual(
            mod.select_asset_name("v0.5.0", system="Linux", machine="aarch64"),
            "pin-vault-v0.5.0-aarch64-unknown-linux-musl.tar.gz",
        )
        with self.assertRaises(ValueError):
            mod.select_asset_name("v0.5.0", system="FreeBSD", machine="x86_64")

    def test_write_update_cache_atomic_compact_json(self):
        mod = load_install_module()
        with tempfile.TemporaryDirectory() as tmpdir:
            vault_dir = pathlib.Path(tmpdir) / "vault-home"
            cache_path = mod.write_update_cache("v0.5.0", vault_dir=vault_dir, checked_at=1700000000)
            self.assertEqual(cache_path, vault_dir / "update-check.json")
            raw = cache_path.read_bytes()
            self.assertFalse(raw.startswith(b"\xef\xbb\xbf"))
            self.assertNotIn(b"\r", raw)
            data = json.loads(raw.decode("utf-8"))
            self.assertEqual(data, {"checked_at": 1700000000, "latest_version": "v0.5.0"})
            # Overwrite cleanly with newer version and no leftover temp files.
            mod.write_update_cache("v0.6.0", vault_dir=vault_dir, checked_at=1700000100)
            updated = json.loads(cache_path.read_text(encoding="utf-8"))
            self.assertEqual(updated, {"checked_at": 1700000100, "latest_version": "v0.6.0"})
            self.assertEqual([p.name for p in vault_dir.iterdir()], ["update-check.json"])

    def test_cli_check_mode_writes_cache_with_local_api_file(self):
        mod = load_install_module()
        with tempfile.TemporaryDirectory() as tmpdir:
            root = pathlib.Path(tmpdir)
            vault_dir = root / "vault"
            api_file = root / "latest.json"
            api_file.write_text(json.dumps({"tag_name": "v0.5.2", "assets": []}), encoding="utf-8")

            stdout = io.StringIO()
            env_patch = {"PIN_VAULT_HOME": str(vault_dir), "PIN_VAULT_UPDATE_API_URL": api_file.as_uri()}
            with mock.patch.dict(os.environ, env_patch, clear=False), contextlib.redirect_stdout(stdout):
                rc = mod.main(["--check"])

            self.assertEqual(rc, 0)
            self.assertEqual(stdout.getvalue().strip(), "v0.5.2")
            cache_path = vault_dir / "update-check.json"
            self.assertTrue(cache_path.is_file())
            cache_data = json.loads(cache_path.read_text(encoding="utf-8"))
            self.assertEqual(cache_data["latest_version"], "v0.5.2")
            self.assertIsInstance(cache_data["checked_at"], int)
            self.assertGreater(cache_data["checked_at"], 0)


class WindowsUpdaterStructureTest(unittest.TestCase):
    def test_windows_update_script_present_and_utf8_lf(self):
        self.assertTrue(WIN_UPDATE_PS1.is_file(), "windows/pin-vault-update.ps1 missing")
        raw = WIN_UPDATE_PS1.read_bytes()
        self.assertFalse(raw.startswith(b"\xef\xbb\xbf"), "BOM not allowed")
        self.assertNotIn(b"\r", raw, "CRLF not allowed")
        text = raw.decode("utf-8")
        for token in (
            "-Check",
            "--check",
            "PIN_VAULT_UPDATE_API_URL",
            "https://api.github.com/repos/hanzhad/pin-vault/releases/latest",
            "update-check.json",
            "checked_at",
            "latest_version",
            "SHA256SUMS.txt",
            "Get-FileHash",
            "Stop-Process",
            "pin-vault-gui",
            "install.ps1",
        ):
            self.assertIn(token, text, f"missing expected token {token!r} in pin-vault-update.ps1")

    def test_windows_install_script_handles_updater_and_shim(self):
        raw = WIN_INSTALL_PS1.read_bytes()
        self.assertFalse(raw.startswith(b"\xef\xbb\xbf"), "BOM not allowed")
        self.assertNotIn(b"\r", raw, "CRLF not allowed")
        text = raw.decode("utf-8")
        for token in (
            "pin-vault-update.ps1",
            "pin-vault-update.cmd",
            "-NoProfile -ExecutionPolicy Bypass -File",
            "%~dp0pin-vault-update.ps1",
        ):
            self.assertIn(token, text, f"missing expected token {token!r} in windows/install.ps1")

    def test_release_workflow_packages_windows_updater(self):
        text = RELEASE_YML.read_text(encoding="utf-8")
        self.assertIn("windows\\pin-vault-update.ps1", text)


if __name__ == "__main__":
    unittest.main()
