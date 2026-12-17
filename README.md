# pin-vault

[![CI](https://github.com/hanzhad/pin-vault/actions/workflows/ci.yml/badge.svg)](https://github.com/hanzhad/pin-vault/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

`pin-vault` is a native Rust CLI tool with an optional desktop companion (`pin-vault-gui`).
It protects local secrets behind one user PIN and one machine-bound outer layer.
It delivers each decrypted secret to its receiver on `stdin` without a shell.

## Security Boundaries

- **Local CLI and optional GUI only:** `pin-vault` runs only on the local machine.
- **Zero network surface:** `pin-vault` opens zero network ports and starts zero background servers.
- **Zero MCP surface:** `pin-vault` never provides an MCP server, `mcp/` directory, `plugin/` bundle, or MCP installer.
- **Zero plaintext secrets on disk:** Entries use the `pin-vault4` binary format inside `$PIN_VAULT_HOME/<name>.bin` (`0700` directory, `0600` files).
- **Zero PIN storage:** Disk files never store the PIN or a PIN hash.
- **Authenticated encryption:** `pin-vault4` uses `Argon2id` (`64 MiB`, `t=3`, `p=1`) and `XChaCha20-Poly1305` with AAD bound to the header and entry name.
- **Verified receivers:** `pin-vault unlock` reads `receiver_argv` only from the AEAD-verified payload, never from `.meta` (where `receiver_command` is a read-only display copy).
- **Zeroized memory:** `Zeroizing` buffers clear PINs, keys, notes, and secrets before return or panic.
- **Direct `stdin` delivery:** `pin-vault unlock` passes each secret to `argv[0]` over `stdin` without a shell.

## Platform Matrix

| Platform | Outer Layer | GUI Support | Notes |
| --- | --- | --- | --- |
| `Linux / VPS` | `PIN_VAULT_WRAP` | Optional on desktop | Static `musl` CLI binary has zero GUI or shared-library dependencies. |
| `macOS` | Login Keychain (`security-framework`) | `pin-vault-gui` | Uses `getpwuid(geteuid())` and `PIN_VAULT_KEYCHAIN_SERVICE`. |
| `Windows` | Win32 DPAPI (`CryptProtectData`) | `pin-vault-gui.exe` | Supports native vaults and `--wsl-distro` WSL vaults. |
| `WSL` | Windows DPAPI via `powershell.exe` | `pin-vault-gui` or `.exe` | Falls back to `%LOCALAPPDATA%\pin-vault` when the Linux vault is absent. |

## Build and Install

### Release Archives (Windows and macOS)

On Windows, extract the `.zip` archive and run `install.ps1` from PowerShell:

```powershell
# Install pin-vault.exe and pin-vault-gui.exe to %LOCALAPPDATA%\pin-vault\bin,
# add the directory to user PATH, and create a Start Menu shortcut
.\install.ps1

# Remove binaries, user PATH entry, and shortcut (preserves vault data)
.\install.ps1 -Uninstall
```

Pass `-NoShortcut` to skip the Start Menu shortcut.

On macOS, extract the `.tar.gz` archive and copy `PinVault.app` to `/Applications`:

```sh
cp -R PinVault.app /Applications/
install -m 0755 pin-vault /usr/local/bin/pin-vault
```

Launch `PinVault` from Applications or Spotlight, and run `pin-vault` from the terminal.

### Build from Source

Build the CLI binary or both workspace binaries from source (`rustc >= 1.78`):

```sh
# Build the headless CLI binary (`pin-vault`)
cargo build -p pin-vault-cli --locked --release

# Build the optional desktop GUI (`pin-vault-gui`)
cargo build -p pin-vault-gui --locked --release
```

On Ubuntu desktop, install the GUI system packages before building `pin-vault-gui`:

```sh
sudo apt-get install -y \
  pkg-config libgl1-mesa-dev libxkbcommon-dev libwayland-dev \
  libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev
```

For headless Linux servers, build the static `musl` CLI binary:

```sh
cargo build -p pin-vault-cli --locked --release --target x86_64-unknown-linux-musl
```

## Quick Start

1. Export `PIN_VAULT_WRAP` on native Linux hosts before you write or unlock entries.
2. Add a secret with non-secret metadata:

```sh
pin-vault add ci-runners \
  --receiver "/usr/local/bin/ci-runners unlock --owner <owner> --stdin" \
  --note "GitHub self-hosted runner PAT" \
  --kind token \
  --tag ci --tag github \
  --expects "PAT token on stdin" \
  --receiver-target ci-runners
```

3. Inspect metadata without a PIN:

```sh
pin-vault list --json
pin-vault status --json
```

4. Unlock entries after a reboot with one PIN prompt:

```sh
# Unlock all entries in ASCII order
pin-vault unlock

# Unlock specific entries or tags
pin-vault unlock ci-runners
pin-vault unlock --tag ci

# Prompt for the PIN with the graphical dialog
pin-vault unlock --gui
```

## Headless `--stdin` Usage

Warning: On headless `Linux / VPS` hosts, export `PIN_VAULT_WRAP` before you run `add`, `update`, `remove`, `repin`, or `migrate`.

Pipe raw secret bytes via `--stdin` to preserve newlines and binary bytes:

```sh
pin-vault add deploy-key --stdin --receiver "/usr/local/bin/load-key" < ~/.ssh/deploy_key
pin-vault update deploy-key --token --stdin < ~/.ssh/deploy_key_next
```

Pass `--receiver ""` when an entry has no receiver command.
Use repeatable `--receiver-arg <a>` flags when receiver arguments contain spaces or special characters.

## Metadata Commands (`list` and `status`)

Both `list` and `status` read only `<name>.meta` sidecars and directory entries.

- They never prompt for a PIN.
- They never call `OuterLayer::unwrap`.
- They never expose secrets, notes, or PINs (`receiver_command` is a read-only display copy; `unlock` executes only the AEAD-verified `receiver_argv` from `.bin`).
- They output compact UTF-8 JSON ending with LF (`\n`) sorted by `name` in ASCII order.

### `pin-vault status --json` (Schema v2)

```json
{
  "version": 2,
  "vault_exists": true,
  "entry_count": 2,
  "legacy_count": 1,
  "entries": [
    {
      "name": "ci-runners",
      "format": "pin-vault4",
      "receiver_present": true,
      "receiver_command": "/usr/local/bin/ci-runners unlock --owner <owner> --stdin",
      "kind": "token",
      "description": "GitHub runner PAT",
      "tags": ["ci", "github"],
      "expects": "PAT on stdin",
      "receiver_target": "ci-runners"
    },
    {
      "name": "legacy-entry",
      "format": null,
      "receiver_present": null,
      "receiver_command": null,
      "kind": null,
      "description": null,
      "tags": [],
      "expects": null,
      "receiver_target": null
    }
  ]
}
```

Pass `--schema 1` to `pin-vault status --json` for v1 output:

```json
{"version":1,"entries":[{"name":"ci-runners","receiver_present":true}]}
```

### `pin-vault list --json`

```sh
pin-vault list --json --tag ci --kind token
```

`list --json` prints `{"version":2,"entries":[...]}` and exits `0` even on an empty or missing vault.

## Legacy `pin-vault3` Compatibility and Migration

`pin-vault` reads existing `pin-vault1`, `pin-vault2`, and `pin-vault3` entries non-destructively during `get` and `unlock`.
Run `pin-vault migrate` to upgrade legacy entries atomically to `pin-vault4` and schema-2 `.meta` files:

```sh
pin-vault migrate
```

`update` and `repin` also upgrade touched or all legacy entries to `pin-vault4`.

## Commands

| Command | Action |
| --- | --- |
| `list [--json] [--tag <t>]... [--kind <k>]` | List non-secret entry metadata without a PIN. |
| `status [--json] [--schema <1\|2>]` | Show vault summary or JSON metadata without a PIN. |
| `add <name> [--stdin] [--receiver <cmd> \| --receiver-arg <a>...] [--note <text>] [metadata flags]` | Encrypt and store a new `pin-vault4` entry. |
| `get [name]` | Decrypt and display one secret (alternate screen on TTY, raw bytes on pipe). |
| `update [name] [--token [--stdin] \| --receiver <cmd> \| --receiver-arg <a>... \| --note <text>] [metadata flags]` | Update one secret payload part or metadata fields. |
| `remove <name>` | Verify the PIN and delete `<name>.bin` and `<name>.meta`. |
| `unlock [names...] [--tag <t>]... [--group <t>]... [--gui]` | Decrypt matching entries and pipe secrets to receivers on `stdin`. |
| `repin` | Re-encrypt all entries atomically under a new PIN. |
| `migrate [names...]` | Upgrade legacy `pin-vault1`/`2`/`3` entries atomically to `pin-vault4`. |
| `gui` | Launch the optional `pin-vault-gui` desktop manager. |

All commands accept `--wsl-distro <name>` on Windows (or `PIN_VAULT_WSL_DISTRO`) to target a WSL vault.

## Windows and WSL Logon Task

Register the logon unlock task from PowerShell without elevation:

```powershell
# Native Windows GUI logon unlock (pin-vault-gui.exe --unlock-on-logon)
.\windows\install-logon-task.ps1

# WSL mode calling pin-vault unlock --gui inside a distro
.\windows\install-logon-task.ps1 -Distro Ubuntu-24.04 -InstallDir /home/user/.local/bin
```

Pass `-Remove` to unregister the scheduled task.

## Documentation and Tests

- [Architecture and Threat Model](docs/architecture.md) — crate layout, `pin-vault4` cryptography, memory hygiene, JSON contracts, and desktop UI model.
- [Custom Wrapper Guide](docs/custom-wrapper.md) — `PIN_VAULT_WRAP` contract, Linux recipes, and test environment seams.
- [Security Policy](SECURITY.md) and [Contributing](CONTRIBUTING.md).

Run the full test and safety suite before committing:

```sh
cargo test --workspace --features test-seams --locked
cargo clippy --workspace --all-targets --features test-seams --locked -- -D warnings
cargo build -p pin-vault-cli --features test-seams --locked
PIN_VAULT_BIN="$PWD/target/debug/pin-vault" bash tests/test-pin-vault.sh
python3 -m unittest discover -s tests -v
python3 scripts/scan.py --tree .
python3 scripts/scan.py --history
```

## Local Agentic Engineering Stack

| Repository | Role |
| --- | --- |
| [`agent-dev-slots`](https://github.com/hanzhad/agent-dev-slots) | Isolated, leased dev containers for parallel coding agents. |
| [`pin-vault`](https://github.com/hanzhad/pin-vault) *(this repo)* | PIN-protected, machine-bound credential vault with `stdin` daemon unlock. |
| [`self-hosted-ci-runners`](https://github.com/hanzhad/self-hosted-ci-runners) | Standalone single-use GitHub Actions runners with RAM-only credentials. |
| [`pr-auto-review`](https://github.com/hanzhad/pr-auto-review) | Sandboxed continuous PR auto-reviewer across repositories. |
| [`delivery-gate`](https://github.com/hanzhad/delivery-gate) | Deterministic PR merge gate and guard policy engine. |
| [`ops-console`](https://github.com/hanzhad/ops-console) | Read-only local operations console for slots, CI queue, and API quota. |
