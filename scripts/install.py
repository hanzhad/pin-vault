#!/usr/bin/env python3
"""Cross-platform installer and updater for pin-vault release archives.

Uses Python 3 standard library only. Supports --check to query the latest
GitHub release and write update-check.json atomically, or default install mode
to download, verify SHA-256 against SHA256SUMS.txt, extract, and install.
"""

import argparse
import hashlib
import hmac
import json
import os
import pathlib
import platform
import re
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.request
import zipfile

DEFAULT_API_URL = "https://api.github.com/repos/hanzhad/pin-vault/releases/latest"
DEFAULT_RELEASE_BASE = "https://github.com/hanzhad/pin-vault/releases/download"
SHA256_LINE_RE = re.compile(r"^([0-9a-fA-F]{64})\s+\*?(\./)?(.+)$")
HEX64_RE = re.compile(r"^[0-9a-fA-F]{64}$")
SEMVER_RE = re.compile(r"^[vV]?(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$")


def parse_sha256sums(text):
    """Parse a SHA256SUMS.txt file into a {filename: lowercase_hex} dict."""
    entries = {}
    for raw_line in text.splitlines():
        line = raw_line.strip()
        if not line:
            continue
        match = SHA256_LINE_RE.match(line)
        if not match:
            raise ValueError(f"Invalid SHA256SUMS line: {line!r}")
        digest = match.group(1).lower()
        filename = match.group(3).strip()
        if not filename:
            raise ValueError(f"Missing filename in SHA256SUMS line: {line!r}")
        entries[filename] = digest
    return entries


def verify_sha256(path, expected_hex):
    """Verify the SHA-256 digest of a file against expected_hex."""
    if not isinstance(expected_hex, str):
        return False
    expected = expected_hex.strip().lower()
    if not HEX64_RE.match(expected):
        return False
    hasher = hashlib.sha256()
    with open(path, "rb") as handle:
        while True:
            chunk = handle.read(65536)
            if not chunk:
                break
            hasher.update(chunk)
    return hmac.compare_digest(hasher.hexdigest().lower(), expected)


def _parse_semver(version):
    match = SEMVER_RE.match(version.strip())
    if not match:
        raise ValueError(f"Invalid semver string: {version!r}")
    core = (int(match.group(1)), int(match.group(2)), int(match.group(3)))
    prerelease = match.group(4)
    return core, prerelease


def _compare_prerelease(left, right):
    if left is None and right is None:
        return 0
    if left is None:
        return 1
    if right is None:
        return -1
    left_parts = left.split(".")
    right_parts = right.split(".")
    for l_part, r_part in zip(left_parts, right_parts):
        l_num = l_part.isdigit()
        r_num = r_part.isdigit()
        if l_num and r_num:
            diff = int(l_part) - int(r_part)
        elif l_num:
            return -1
        elif r_num:
            return 1
        else:
            diff = -1 if l_part < r_part else (1 if l_part > r_part else 0)
        if diff != 0:
            return diff
    return len(left_parts) - len(right_parts)


def is_newer_version(current, latest):
    """Return True if semver string latest is strictly newer than current."""
    cur_core, cur_pre = _parse_semver(current)
    lat_core, lat_pre = _parse_semver(latest)
    if lat_core != cur_core:
        return lat_core > cur_core
    return _compare_prerelease(lat_pre, cur_pre) > 0


def select_asset_name(tag, *, system=None, machine=None, with_gui=False):
    """Return the GitHub Release asset filename for the given platform."""
    sys_name = (system if system is not None else platform.system()).lower()
    mach_name = (machine if machine is not None else platform.machine()).lower()

    arch_map = {
        "x86_64": "x86_64",
        "amd64": "x86_64",
        "aarch64": "aarch64",
        "arm64": "aarch64",
    }
    arch = arch_map.get(mach_name)

    if sys_name == "windows" and arch == "x86_64":
        return f"pin-vault-{tag}-x86_64-pc-windows-msvc.zip"
    if sys_name == "darwin" and arch in ("aarch64", "x86_64"):
        return f"pin-vault-{tag}-{arch}-apple-darwin.tar.gz"
    if sys_name == "linux" and arch == "x86_64":
        libc = "gnu" if with_gui else "musl"
        return f"pin-vault-{tag}-x86_64-unknown-linux-{libc}.tar.gz"
    if sys_name == "linux" and arch == "aarch64":
        return f"pin-vault-{tag}-aarch64-unknown-linux-musl.tar.gz"
    raise ValueError(f"Unsupported platform: {system or platform.system()} {machine or platform.machine()}")


def resolve_vault_dir(vault_dir=None):
    """Resolve the pin-vault home directory."""
    if vault_dir is not None:
        return pathlib.Path(vault_dir)
    env_home = os.environ.get("PIN_VAULT_HOME", "").strip()
    if env_home:
        return pathlib.Path(env_home)
    if platform.system().lower() == "windows":
        local_app_data = os.environ.get("LOCALAPPDATA", "").strip()
        if not local_app_data:
            raise RuntimeError("LOCALAPPDATA is not set")
        return pathlib.Path(local_app_data) / "pin-vault"
    return pathlib.Path.home() / ".local" / "share" / "pin-vault"


def write_update_cache(latest_version, *, vault_dir=None, checked_at=None):
    """Atomically write update-check.json with compact UTF-8 LF JSON."""
    target_dir = resolve_vault_dir(vault_dir)
    target_dir.mkdir(parents=True, exist_ok=True)
    ts = int(time.time()) if checked_at is None else int(checked_at)
    payload = json.dumps(
        {"checked_at": ts, "latest_version": latest_version},
        separators=(",", ":"),
    ) + "\n"
    cache_path = target_dir / "update-check.json"
    fd, tmp_name = tempfile.mkstemp(prefix=".update-check.", suffix=".tmp", dir=str(target_dir))
    tmp_path = pathlib.Path(tmp_name)
    try:
        with os.fdopen(fd, "wb") as handle:
            handle.write(payload.encode("utf-8"))
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(tmp_path, cache_path)
    except Exception:
        try:
            tmp_path.unlink(missing_ok=True)
        except OSError:
            pass
        raise
    return cache_path


def _open_url(url, accept=None):
    headers = {"User-Agent": "pin-vault-updater"}
    if accept:
        headers["Accept"] = accept
    req = urllib.request.Request(url, headers=headers)
    return urllib.request.urlopen(req, timeout=60)


def fetch_release_metadata(api_url):
    """Fetch and parse GitHub release metadata JSON."""
    with _open_url(api_url, accept="application/vnd.github+json") as resp:
        return json.loads(resp.read().decode("utf-8"))


def _download_file(url, dest):
    with _open_url(url) as resp, open(dest, "wb") as handle:
        shutil.copyfileobj(resp, handle)


def _find_asset_url(release, tag, asset_name):
    for asset in release.get("assets", []) or []:
        if asset.get("name") == asset_name and asset.get("browser_download_url"):
            return asset["browser_download_url"]
    return f"{DEFAULT_RELEASE_BASE}/{tag}/{asset_name}"


def _safe_extract_zip(zip_path, dest_dir):
    dest_resolved = dest_dir.resolve()
    with zipfile.ZipFile(zip_path, "r") as zf:
        for member in zf.infolist():
            target = (dest_dir / member.filename).resolve()
            if not str(target).startswith(str(dest_resolved) + os.sep) and target != dest_resolved:
                raise ValueError(f"Unsafe zip member path: {member.filename}")
        zf.extractall(dest_dir)


def _safe_extract_tar(tar_path, dest_dir):
    dest_resolved = dest_dir.resolve()
    with tarfile.open(tar_path, "r:gz") as tf:
        for member in tf.getmembers():
            target = (dest_dir / member.name).resolve()
            if not str(target).startswith(str(dest_resolved) + os.sep) and target != dest_resolved:
                raise ValueError(f"Unsafe tar member path: {member.name}")
        tf.extractall(dest_dir)


def _install_unix_binaries(extract_dir, install_dir):
    install_dir.mkdir(parents=True, exist_ok=True)
    installed = []
    for name in ("pin-vault", "pin-vault-gui"):
        matches = [p for p in extract_dir.rglob(name) if p.is_file() and "PinVault.app" not in p.parts]
        if not matches:
            continue
        src = matches[0]
        dst = install_dir / name
        tmp = install_dir / f".{name}.tmp.{os.getpid()}"
        shutil.copy2(src, tmp)
        tmp.chmod(stat.S_IRWXU | stat.S_IRGRP | stat.S_IXGRP | stat.S_IROTH | stat.S_IXOTH)
        os.replace(tmp, dst)
        installed.append(dst)
    if not installed:
        raise RuntimeError("No pin-vault binaries found in archive")
    return installed


def main(argv=None):
    """CLI entry point for pin-vault cross-platform installer and updater."""
    parser = argparse.ArgumentParser(description="Install or update pin-vault from GitHub Releases.")
    parser.add_argument("--check", action="store_true", help="Check latest release tag and update update-check.json.")
    parser.add_argument("--current", default=None, help="Installed version string to compare against the latest release.")
    parser.add_argument("--force", action="store_true", help="Install even when --current is already up to date.")
    parser.add_argument("--with-gui", action="store_true", help="Download GUI build on Linux x86_64.")
    parser.add_argument("--install-dir", default=None, help="Target directory for installed binaries.")
    args = parser.parse_args(argv)

    api_url = os.environ.get("PIN_VAULT_UPDATE_API_URL", "").strip() or DEFAULT_API_URL
    release = fetch_release_metadata(api_url)
    tag = release.get("tag_name", "").strip()
    if not tag:
        print("Error: release metadata missing tag_name", file=sys.stderr)
        return 1

    if args.check:
        write_update_cache(tag)
        if args.current:
            status = "update available" if is_newer_version(args.current, tag) else "up to date"
            print(f"{tag} ({status})")
        else:
            print(tag)
        return 0

    if args.current and not args.force and not is_newer_version(args.current, tag):
        write_update_cache(tag)
        print(f"pin-vault is already up to date ({args.current})")
        return 0

    asset_name = select_asset_name(tag, with_gui=args.with_gui)
    asset_url = _find_asset_url(release, tag, asset_name)
    sums_url = _find_asset_url(release, tag, "SHA256SUMS.txt")

    with tempfile.TemporaryDirectory(prefix="pin-vault-install-") as tmpdir:
        tmp_root = pathlib.Path(tmpdir)
        archive_path = tmp_root / asset_name
        sums_path = tmp_root / "SHA256SUMS.txt"
        extract_dir = tmp_root / "extract"
        extract_dir.mkdir()

        _download_file(sums_url, sums_path)
        _download_file(asset_url, archive_path)

        sums = parse_sha256sums(sums_path.read_text(encoding="utf-8"))
        expected = sums.get(asset_name)
        if not expected or not verify_sha256(archive_path, expected):
            print(f"Error: SHA-256 verification failed for {asset_name}", file=sys.stderr)
            return 1

        if asset_name.endswith(".zip"):
            _safe_extract_zip(archive_path, extract_dir)
            install_ps1 = next(extract_dir.rglob("install.ps1"), None)
            if install_ps1 is None:
                print(f"Error: install.ps1 not found in {asset_name}", file=sys.stderr)
                return 1
            cmd = [
                "powershell.exe",
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                str(install_ps1),
                "-SourceDir",
                str(install_ps1.parent),
            ]
            if args.install_dir:
                cmd.extend(["-InstallDir", args.install_dir])
            subprocess.run(cmd, check=True)
        else:
            _safe_extract_tar(archive_path, extract_dir)
            install_dir = pathlib.Path(args.install_dir) if args.install_dir else (pathlib.Path.home() / ".local" / "bin")
            installed = _install_unix_binaries(extract_dir, install_dir)
            for path in installed:
                print(f"installed: {path}")

    write_update_cache(tag)
    print(f"pin-vault updated to {tag}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
