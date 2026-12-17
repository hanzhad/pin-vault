# Custom Outer Wrapper and Test Seams

On native Linux or headless servers without Windows DPAPI or macOS Keychain, set `PIN_VAULT_WRAP` to an executable that implements `wrap` and `unwrap` over `stdin` and `stdout`.

## `PIN_VAULT_WRAP` Contract

`pin-vault` spawns `"$PIN_VAULT_WRAP"` directly without a shell:

- **Write (`add`, `update`, `repin`, `migrate`):** Calls `"$PIN_VAULT_WRAP" wrap`.
  - `stdin`: `pin-vault4` binary envelope bytes (`PVLT...`).
  - `stdout`: wrapped bytes written atomically to `$PIN_VAULT_HOME/<name>.bin`.
- **Read (`get`, `unlock`, `remove`, `repin`, `migrate`):** Calls `"$PIN_VAULT_WRAP" unwrap`.
  - `stdin`: contents of `$PIN_VAULT_HOME/<name>.bin`.
  - `stdout`: unwrapped inner envelope bytes (`pin-vault4` or legacy `Salted__`).
- Any non-zero exit status aborts the operation with exit code `69` before any secret is exposed or delivered.
- Read-only `list` and `status` commands never invoke `PIN_VAULT_WRAP`.

## Recipe: `systemd-creds` (Headless Linux / VPS)

Encrypt a 32-byte host wrapping key with `systemd-creds` or wrap payloads directly with `systemd-creds`:

```sh
#!/usr/bin/env bash
set -euo pipefail
case "${1:-}" in
  wrap)   exec systemd-creds encrypt --name=pin-vault - - ;;
  unwrap) exec systemd-creds decrypt --name=pin-vault - - ;;
  *)      exit 64 ;;
esac
```

Make the wrapper executable (`chmod 0700`) and export `PIN_VAULT_WRAP=/path/to/pin-vault-systemd-wrap`.

## Recipe: `secret-tool` (Linux Desktop Keyring)

Store a 32-byte random machine key in your desktop keyring once:

```sh
head -c 32 /dev/urandom | base64 | secret-tool store --label="pin-vault outer key" service pin-vault account outer
```

Point `PIN_VAULT_WRAP` at this executable wrapper:

```sh
#!/usr/bin/env bash
set -euo pipefail
key="$(secret-tool lookup service pin-vault account outer)"
case "${1:-}" in
  wrap)   exec openssl enc -aes-256-cbc -pbkdf2 -iter 100000 -salt -pass "pass:$key" ;;
  unwrap) exec openssl enc -d -aes-256-cbc -pbkdf2 -iter 100000 -pass "pass:$key" ;;
  *)      exit 64 ;;
esac
```

## Runtime and Test Environment Variables

| Variable | Purpose |
| --- | --- |
| `PIN_VAULT_HOME` | Override the default vault directory (`~/.local/share/pin-vault` or `%LOCALAPPDATA%\pin-vault`). |
| `PIN_VAULT_WRAP` | Override platform outer-layer detection with a custom `wrap`/`unwrap` executable. |
| `PIN_VAULT_KEYCHAIN_SERVICE` | Override the macOS login Keychain service name (default `pin-vault`). |
| `PIN_VAULT_WSL_DISTRO` | Target a specific WSL distribution vault from Windows. |
| `PIN_VAULT_INPUT_FD` | Read scripted prompt lines from an open Unix file descriptor instead of `/dev/tty`. |
| `PIN_VAULT_KEY_FD` | Read arrow-key menu navigation bytes from an open Unix file descriptor. |
| `PIN_VAULT_GUI_BIN` | Override `pin-vault-gui` discovery during `unlock --gui` and `gui` testing. |

## Compile-Time `test-seams` Cargo Feature

Automated tests compile with `--features test-seams` to enable deterministic speedups and failure injection:

- `PIN_VAULT_TEST_ITER`: Valid base-10 integer in `1000..600000` lowers legacy PBKDF2 iterations and selects fast Argon2id (`1024 KiB`, `t=1`, `p=1`).
- `PIN_VAULT_TEST_KDF=fast`: Selects fast Argon2id (`1024 KiB`, `t=1`, `p=1`) for test vaults.
- `PIN_VAULT_TEST_FAULT`: Injects simulated I/O failures mid-`store`, mid-`repin`, and mid-`migrate` to verify atomic rollback.

Release binaries omit `test-seams` at compile time and ignore `PIN_VAULT_TEST_ITER`, `PIN_VAULT_TEST_KDF`, and `PIN_VAULT_TEST_FAULT`.
