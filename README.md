# pin-vault

[![CI](https://github.com/hanzhad/pin-vault/actions/workflows/ci.yml/badge.svg)](https://github.com/hanzhad/pin-vault/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

`pin-vault` protects local machine tokens behind one PIN and one machine-bound outer layer.
It delivers each decrypted secret to its receiver on `stdin` after a reboot.

## Security Boundaries

- **Owner-TTY CLI only:** `pin-vault` is strictly an owner-TTY CLI tool.
- **No MCP server:** `pin-vault` never exposes an MCP server, `mcp/` directory, `plugin/` bundle, or MCP installer.
- **Zero plaintext secrets on disk:** Entries store encrypted `pin-vault3` payloads in `$PIN_VAULT_HOME/<name>.bin` (`0700` directory, `0600` files).
- **No secrets in arguments or environment:** `pin-vault unlock` pipes each secret to its receiver command on `stdin`.
- **Two-layer encryption:** Each entry uses `AES-256-CBC` (`PBKDF2`, `600,000` iterations, inside-encryption `SHA-256`) and a machine-bound outer layer.

## Platform Matrix

| Platform | Outer Layer | Notes |
| --- | --- | --- |
| `Linux / VPS` | `PIN_VAULT_WRAP` | Set `PIN_VAULT_WRAP` to a custom wrapper executable. |
| `macOS` | `macos/keychain.sh` | Stores a 256-bit wrapping key in the login Keychain (`PIN_VAULT_KEYCHAIN_SERVICE`). |
| `Windows/WSL` | `windows/dpapi.sh` | Wraps payloads with Windows DPAPI (`CurrentUser`) via `powershell.exe` over WSL interop. |

All platforms require `bash` (`>= 3.2`), `openssl`, `awk`, and `base64`.

## Quick Start

Symlink `pin-vault` into a directory on your `PATH`:

```sh
ln -s /path/to/pin-vault/pin-vault ~/.local/bin/pin-vault
```

Store a token, inspect stored metadata without a PIN, and unlock entries after a reboot:

```sh
# 1. Store a token (prompts hidden for PIN and secret)
pin-vault add ci-runners \
  --receiver "/usr/local/bin/ci-runners unlock --owner <owner> --stdin" \
  --note "GitHub self-hosted runner PAT (rotate quarterly)"

# 2. List entry names without a PIN
pin-vault status

# 3. Print read-only JSON metadata without a PIN
pin-vault status --json

# 4. Prompt for the PIN once and pipe each secret to its receiver stdin
pin-vault unlock
```

## Headless `--stdin` Usage

Warning: On headless `Linux / VPS` hosts, export `PIN_VAULT_WRAP` before you run `add`, `update`, or `unlock`.

Use `--stdin` to pipe raw secret bytes or multi-line keys without terminal paste interaction:

```sh
# Store a new multi-line key or token from stdin
pin-vault add deploy-key --stdin --receiver "/usr/local/bin/load-key" < ~/.ssh/deploy_key

# Replace an existing secret from stdin while keeping its receiver and note
pin-vault update deploy-key --token --stdin < ~/.ssh/deploy_key_next
```

Provide `--receiver ""` when an entry has no receiver command.

## `pin-vault status --json` Contract

`pin-vault status --json` inspects `$PIN_VAULT_HOME` (`~/.local/share/pin-vault` by default) in read-only mode.

- It never prompts for a PIN.
- It never invokes `$PIN_VAULT_WRAP` (`unwrap`).
- It never reads or prints secret values, notes, or receiver command strings.
- It ignores non-`.bin` files, invalid names, and orphan `.meta` files.
- It outputs sorted UTF-8 JSON terminated by a single LF (`\n`).

Each `store()` (`add` or `update`) and `repin` call writes a `0600` sidecar `$PIN_VAULT_HOME/<name>.meta` containing only:

```ini
receiver_present=1
format=pin-vault3
```

`pin-vault remove <name>` deletes both `<name>.bin` and `<name>.meta` after PIN verification.

### JSON Schema

Populated vault:

```json
{
  "version": 1,
  "entries": [
    {"name": "ci-runners", "receiver_present": true},
    {"name": "deploy-key", "receiver_present": false},
    {"name": "legacy-entry", "receiver_present": null}
  ]
}
```

Empty or missing vault:

```json
{"version":1,"entries":[]}
```

| Field | Type | Meaning |
| --- | --- | --- |
| `version` | `integer` | Fixed schema version `1`. |
| `entries` | `array` | Entries sorted by `name` in ASCII byte order. |
| `entries[].name` | `string` | Valid entry name matching `[A-Za-z0-9._-]+`. |
| `entries[].receiver_present` | `boolean \| null` | `true` or `false` from `.meta`, or `null` if `.meta` is absent or unparseable. |

Unknown options passed to `pin-vault status` fail with exit code `64` and a usage message on `stderr`.

## Commands

| Command | Action |
| --- | --- |
| `add <name> [--stdin] [--receiver <cmd>] [--note <text>]` | Store a new entry with hidden prompts or `--stdin` secret bytes. |
| `get [name]` | Decrypt and print one secret (note on `stderr` when piped, or alternate screen on a TTY). |
| `update [name] [--receiver <cmd> \| --note <text> \| --token [--stdin]]` | Update one field of an entry and preserve the other two fields. |
| `remove <name>` | Verify the PIN and delete `<name>.bin` and `<name>.meta`. |
| `status [--json]` | Print stored entry names or JSON metadata without a PIN. |
| `unlock [name]` | Prompt for the PIN once and pipe each matching secret to its receiver on `stdin`. |
| `repin` | Re-encrypt all entries atomically under a new PIN and update `.meta` sidecars. |

## Windows/WSL Logon Task

Register the logon unlock window from PowerShell:

```powershell
.\windows\install-logon-task.ps1
# Pass an explicit Linux directory and WSL distro without tilde (~):
.\windows\install-logon-task.ps1 -InstallDir /home/user/Projects/pin-vault -Distro Ubuntu-24.04
```

## Documentation and Tests

- [Architecture and Threat Model](docs/architecture.md) — `pin-vault3` record format, cryptography, and outer wrappers.
- [Custom Wrapper Guide](docs/custom-wrapper.md) — `PIN_VAULT_WRAP` contract and Linux wrapper recipe.
- [Security Policy](SECURITY.md) and [Contributing](CONTRIBUTING.md).

Run the test and safety checks:

```sh
python3 -m unittest discover -s tests -v
bash tests/test-pin-vault.sh
python3 scripts/scan.py --tree .
python3 scripts/scan.py --history
```

## Local Agentic Engineering Stack

| Repository | Role |
| --- | --- |
| [`agent-dev-slots`](https://github.com/hanzhad/agent-dev-slots) | Isolated, leased dev containers for parallel coding agents. |
| [`pin-vault`](https://github.com/hanzhad/pin-vault) *(this repo)* | PIN-protected, machine-bound credential vault with `stdin` daemon unlock. |
| [`self-hosted-ci-runners`](https://github.com/hanzhad/self-hosted-ci-runners) | Standalone single-use GitHub Actions runners with RAM-only credentials |
| [`pr-auto-review`](https://github.com/hanzhad/pr-auto-review) | Sandboxed continuous PR auto-reviewer across repositories. |
| [`delivery-gate`](https://github.com/hanzhad/delivery-gate) | Deterministic PR merge gate and guard policy engine. |
| [`ops-console`](https://github.com/hanzhad/ops-console) | Read-only local operations console for slots, CI queue, and API quota. |
