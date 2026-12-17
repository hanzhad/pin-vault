import importlib.util
import json
import os
import pathlib
import subprocess
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
SCAN_PATH = ROOT / "scripts" / "scan.py"


def load_scan_module():
    spec = importlib.util.spec_from_file_location("scan", SCAN_PATH)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def find_cli_binary():
    env_bin = os.environ.get("PIN_VAULT_BIN")
    if env_bin and os.path.isfile(env_bin):
        return env_bin
    exe = "pin-vault.exe" if os.name == "nt" else "pin-vault"
    candidate = ROOT / "target" / "debug" / exe
    if candidate.is_file():
        return str(candidate)
    return None


class SmokeTest(unittest.TestCase):
    def test_scan_script_loads(self):
        self.assertTrue(SCAN_PATH.is_file(), "scripts/scan.py missing")
        mod = load_scan_module()
        for attr in ("categories", "scan_tree", "scan_history"):
            self.assertTrue(callable(getattr(mod, attr, None)), f"missing {attr}")

    def test_scan_tree_skips_only_root_target(self):
        mod = load_scan_module()
        with tempfile.TemporaryDirectory() as tmpdir:
            root = pathlib.Path(tmpdir)
            root_target_bin = root / "target" / "debug" / "pin-vault"
            root_target_bin.parent.mkdir(parents=True)
            root_target_bin.write_bytes(b"\x7fELF\x00\x00root-binary")

            sub_target_bin = root / "sub" / "target" / "artifact"
            sub_target_bin.parent.mkdir(parents=True)
            sub_target_bin.write_bytes(b"\x7fELF\x00\x00sub-binary")

            loose_bin = root / "loose.bin"
            loose_bin.write_bytes(b"hdr\x00body")

            readme = root / "README.md"
            readme.write_text("clean text\n", encoding="utf-8")

            findings = mod.scan_tree(str(root), [])
            self.assertEqual(
                findings,
                [
                    "loose.bin:0: binary file",
                    "sub/target/artifact:0: binary file",
                ],
            )

    def test_cli_binary_json_smoke_if_present(self):
        cli_bin = find_cli_binary()
        if not cli_bin:
            self.skipTest("pin-vault binary not built")

        with tempfile.TemporaryDirectory() as tmpdir:
            missing_home = os.path.join(tmpdir, "missing-vault")
            env = dict(os.environ)
            env["PIN_VAULT_HOME"] = missing_home

            st = subprocess.run(
                [cli_bin, "status", "--json"],
                env=env,
                stdin=subprocess.DEVNULL,
                capture_output=True,
                check=False,
            )
            self.assertEqual(st.returncode, 0, st.stderr.decode("utf-8", errors="replace"))
            self.assertEqual(st.stderr, b"")
            self.assertFalse(os.path.exists(missing_home))
            st_data = json.loads(st.stdout.decode("utf-8"))
            self.assertEqual(st_data["version"], 2)
            self.assertEqual(st_data["vault_exists"], False)
            self.assertEqual(st_data["entry_count"], 0)
            self.assertEqual(st_data["legacy_count"], 0)
            self.assertEqual(st_data["entries"], [])

            lst = subprocess.run(
                [cli_bin, "list", "--json"],
                env=env,
                stdin=subprocess.DEVNULL,
                capture_output=True,
                check=False,
            )
            self.assertEqual(lst.returncode, 0, lst.stderr.decode("utf-8", errors="replace"))
            self.assertEqual(lst.stderr, b"")
            self.assertFalse(os.path.exists(missing_home))
            lst_data = json.loads(lst.stdout.decode("utf-8"))
            self.assertEqual(lst_data, {"version": 2, "entries": []})


if __name__ == "__main__":
    unittest.main()
