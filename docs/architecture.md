# Architecture and Threat Model

`pin-vault` v2 is a Rust workspace with zero network listeners, zero background daemons, and zero MCP surfaces.

## 1. Workspace and Crate Split

| Crate | Path | Output | GUI Dependencies | Responsibility |
| --- | --- | --- | --- | --- |
| `pin-vault-core` | `crates/pin-vault-core` | Library | None | Cryptography, zeroizing memory, outer layers, atomic storage, and `stdin` delivery. |
| `pin-vault-cli` | `crates/pin-vault-cli` | `pin-vault` | None | CLI parser, JSON metadata commands, terminal menus, test FD seams, and `--gui` delegation. |
| `pin-vault-gui` | `crates/pin-vault-gui` | `pin-vault-gui` | `eframe` / `egui` | Optional desktop vault manager, `--prompt-pin` dialog, and `--unlock-on-logon` runner. |

`pin-vault-cli` uses pure-Rust cryptographic crates (`argon2`, `chacha20poly1305`, `aes`, `cbc`, `pbkdf2`, `sha2`, `hmac`, `rand`, `zeroize`, `base64`, `serde`, `serde_json`).
Platform FFI crates are target-gated so Linux `musl` builds pull zero Windows or macOS crates and zero GUI crates.
Headless `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl` binaries link statically with zero `NEEDED` shared libraries.

## 2. Entry Layout and `pin-vault4` Binary Format

Each entry `<name>` must match `^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$`.
Inside `$PIN_VAULT_HOME` (`0700` on Unix, user ACL on Windows), each entry stores two `0600` files:

1. `<name>.bin`: `OuterLayer::wrap(inner_envelope)`
2. `<name>.meta`: non-secret UTF-8 JSON sidecar

### 2.1 `pin-vault4` Envelope Header and AEAD

Before outer wrapping, `inner_envelope` starts with a fixed 59-byte header followed by ciphertext and a 16-byte Poly1305 tag:

| Offset | Size | Field | Encoding / Value |
| --- | --- | --- | --- |
| `0` | `4` | `magic` | `b"PVLT"` |
| `4` | `1` | `version` | `4` (`pin-vault4`) |
| `5` | `1` | `kdf_id` | `1` (Argon2id v0x13) |
| `6` | `4` | `m_cost_kib` | `u32` little-endian (`65536` production default = 64 MiB) |
| `10` | `4` | `t_cost` | `u32` little-endian (`3` production default) |
| `14` | `4` | `p_cost` | `u32` little-endian (`1` production default) |
| `18` | `16` | `salt` | 16 bytes from `OsRng` |
| `34` | `1` | `aead_id` | `1` (XChaCha20-Poly1305) |
| `35` | `24` | `nonce` | 24 bytes from `OsRng` |
| `59` | `N+16` | `ciphertext` | XChaCha20-Poly1305 ciphertext and 16-byte Poly1305 tag |

Pre-KDF validation checks run before Argon2id executes:

- Envelope length must stay within `75..=131072` bytes (`128 KiB`).
- `magic`, `version`, `kdf_id`, and `aead_id` must match `pin-vault4` constants.
- `t_cost` must stay within `1..=64`, and `p_cost` must stay within `1..=16`.
- `m_cost_kib` must stay within `65536..=1048576` in production builds (or `1024..=1048576` when compiled with Cargo feature `test-seams`).

Key derivation computes a 32-byte key with `Argon2id(pin_bytes, salt, m_cost_kib, t_cost, p_cost)`.
Associated authenticated data (`AAD`) binds the header and entry name:

```text
AAD = header[0..59] || u16_le(entry_name.len()) || entry_name.as_bytes()
```

Any wrong PIN, modified header field, renamed `.bin` file, or tampered ciphertext fails AEAD verification with exit code `77`.
No PIN or PIN hash ever touches disk.

### 2.2 Canonical Inner Payload

AEAD decryption produces a `Zeroizing<Vec<u8>>` payload frame.
New writes use `PAYLOAD_VERSION_2` (`payload_version = 2`); `parse_inner_payload` also reads legacy `PAYLOAD_VERSION_1` (`payload_version = 1`):

- **`PAYLOAD_VERSION_2` (`u8 = 2`):**
  1. `receivers`: `u16_le(count)` (`0..=64`) followed by `count` records, each containing:
     - `target`: `u32_le(len)` + UTF-8 target name
     - `argv`: `u16_le(argc)` followed by `argc` items of `(u32_le(len), utf8_bytes)`
     - `tags`: `u16_le(tag_count)` followed by `tag_count` items of `(u32_le(len), utf8_bytes)`
  2. `secret_value`: `u32_le(len)` + raw secret bytes (`1..=65536` bytes)
  3. `note`: `u32_le(len)` + single-line UTF-8 bytes without `\n` (`0` bytes when absent)
- **`PAYLOAD_VERSION_1` (`u8 = 1`, read-compatible):**
  1. `receiver_argv`: `u16_le(count)` followed by `count` items of `(u32_le(len), utf8_bytes)`
  2. `secret_value` and `note` (same layout as v2)

`parse_inner_payload` validates each length prefix against remaining slice bounds before allocating memory.
It rejects any trailing bytes after `note` with exit code `77`.
During `unlock`, `pin-vault` reads `receivers` exclusively from this AEAD-verified payload.
Modifying `<name>.meta` never alters receiver execution.

## 3. Memory and Terminal Hygiene

- `PinBuffer`, `DerivedKey`, `SecretBytes`, and `DecryptedRecord` wrap sensitive fields in `Zeroizing` or `ZeroizeOnDrop`.
- Every secret-bearing type implements `Debug` to return `"[REDACTED]"`.
- Bounded stream readers pre-allocate `Zeroizing<Vec<u8>>` (`65537` bytes for `--stdin`, exact pre-computed size for base64 decoding).
- Pipe PIN readers (`--gui` and `PIN_VAULT_INPUT_FD`) read byte-by-byte without `BufReader` so unzeroized copies never linger in read buffers.
- `TerminalEchoGuard`, `TerminalRawGuard`, and `ConsoleVtGuard` disable echo or enable raw VT mode via `termios` on Unix and `SetConsoleMode` on Windows, then restore modes in `Drop`.

## 4. Platform Outer Layers (`OuterLayer`)

`DefaultOuterLayer` selects the machine-bound outer wrapper in this priority order:

1. **`PIN_VAULT_WRAP`:** Spawns `"$PIN_VAULT_WRAP" wrap` or `unwrap` directly without a shell and streams bytes via `stdin`/`stdout`.
2. **Windows (`cfg(target_os = "windows")`):** Calls Win32 `CryptProtectData` and `CryptUnprotectData` (`CRYPTPROTECT_UI_FORBIDDEN`, `CurrentUser` scope, zero optional entropy) via `windows-sys`.
3. **WSL on Linux (`WSL_INTEROP` or `microsoft` in `/proc/version`):** Invokes `powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass` with base64 DPAPI `Protect`/`Unprotect` (`CurrentUser`).
4. **macOS (`cfg(target_os = "macos")`):** Resolves the account name via `getpwuid(geteuid())` and accesses `(service = PIN_VAULT_KEYCHAIN_SERVICE || "pin-vault", account)` via `security-framework`. It wraps blobs with `AES-256-CBC` and `PBKDF2-HMAC-SHA256` (`1000` iterations, `Salted__`).
5. **Native headless Linux (no `PIN_VAULT_WRAP`, not WSL):** Exits `69` with instructions to configure `PIN_VAULT_WRAP`.

Note for macOS upgrades from v1: items created by `/usr/bin/security` trust `/usr/bin/security` rather than the Rust binary.
If macOS raises `errSecInteractionNotAllowed` (`-25308`), run `security unlock-keychain`, grant ACL access in Keychain Access, or set `PIN_VAULT_WRAP`.

## 5. Atomic Storage, Rollback, and Fault Injection

- **Single-entry write (`add`, `update`):** Writes `.<name>.<pid>.<rand>.bin.tmp` and `.meta.tmp` (`0600`) and calls `sync_all()`. It verifies `.bin.tmp` is non-empty, renames `.bin.tmp` then `.meta.tmp`, and `fsync`s the vault directory on Unix. Any earlier failure deletes temporary files without touching existing targets.
- **Removal (`remove`):** Verifies the PIN and decrypts `<name>.bin` first, then removes `<name>.bin`, removes `<name>.meta`, and `fsync`s the vault directory.
- **Batch rewrite (`repin`):**
  1. Aborts immediately if stale `.*.bak` files exist in `$PIN_VAULT_HOME`.
  2. Decrypts and verifies all target entries in memory before writing anything.
  3. Stages all `.bin.tmp` and `.meta.tmp` files and calls `sync_all()` on each.
  4. Re-reads and decrypts every staged `.bin.tmp` file under the target PIN.
  5. Moves originals to `.<name>.<pid>.bak`, renames staged `.tmp` files into place, and rolls back all backups on failure.
  6. Deletes `.bak` files and `fsync`s the vault directory.

When compiled with Cargo feature `test-seams`, `FaultHook` and `PIN_VAULT_TEST_FAULT` allow automated tests to inject failures mid-`store` and mid-`repin`.
Production release builds omit `test-seams` and ignore all test environment variables.

## 6. Metadata Sidecars, JSON Contracts, and Delivery

### 6.1 Sidecar `<name>.meta` (Schema 2)

```json
{
  "schema": 2,
  "format": "pin-vault4",
  "receiver_present": true,
  "kind": "token",
  "description": "GitHub self-hosted runner PAT",
  "tags": ["ci", "github"],
  "expects": "PAT token on stdin",
  "receiver_target": "ci-runners",
  "receivers": [
    {
      "target": "ci-runners",
      "command": "/usr/local/bin/ci-runners unlock --owner <owner> --stdin",
      "tags": ["ci"]
    }
  ]
}
```

Each entry in `receivers` is a `ReceiverMetadata` display copy (`target`, `command`, `tags`).
Missing or malformed `.meta` files report `receiver_present: null` and `format: null` without failing `list`.

### 6.2 `list` and `list --json`

`list` exits `0` without calling `OuterLayer::unwrap`, prompting for a PIN, or creating a missing vault directory.
Entries sort by `name` in ASCII byte order, and JSON output is compact UTF-8 ending with LF (`\n`).

- Default `list` prints `NAME` and `DESCRIPTION` columns; default `list --json` returns `{"version":2,"vault_exists":<bool>,"entry_count":<n>,"entries":[{"name":...,"description":...}]}`.
- `--detailed` or any filter (`--name <n>`, `--tag <t>`, `--kind <k>`) enables full metadata output (`VaultEntryInfo` in JSON, full table plus `  receiver: <cmd>` in human output).
- `pin-vault status` is removed and exits `64` with `pin-vault status is gone: use pin-vault list`.

### 6.3 Receiver Execution and Exit Codes

`--receiver` tokenizes commands with POSIX rules on Unix and `CommandLineToArgvW` rules on Windows; `--receiver-arg` and `-- <argv...>` pass exact arguments without parsing.
Repeatable `--receiver <target>=<cmd>`, `update --add-receiver`, and `update --remove-receiver` manage multiple named receivers per entry.
Pre-PIN checks verify `argv[0]` exists as an executable (`PATH` on Unix, `PATH` + `PATHEXT` on Windows).
`unlock` filters receivers by `--target` or `--tag`, spawns each `argv[0]` directly without a shell, writes secret bytes solely to `stdin`, and continues to remaining receivers if one fails.

| Code | Meaning |
| --- | --- |
| `0` | Success. |
| `1` | Receiver failure or unexpected I/O error. |
| `64` | Usage error, invalid name or flag, PIN policy failure, empty or oversized secret, or duplicate entry. |
| `66` | Missing entry, empty vault, or empty filter match. |
| `69` | Outer layer missing, locked, or failed (or GUI binary/display unavailable). |
| `77` | Wrong PIN, 3-attempt limit reached, AEAD/SHA-256 verification failure, or cancelled PIN prompt. |

## 8. Windows and WSL Vault Path Resolution

`resolve_vault_dir` selects the vault directory in this order:

1. `PIN_VAULT_HOME` when set and non-empty.
2. On Windows, `--wsl-distro <name>` or `PIN_VAULT_WSL_DISTRO`: queries `wsl.exe -d <distro> -- sh -c 'printf %s "$HOME"'` and maps to `\\wsl.localhost\<distro>\<home_rel>\.local\share\pin-vault`.
3. On Windows without WSL targeting: `%LOCALAPPDATA%\pin-vault`.
4. On Unix: `$HOME/.local/share/pin-vault`. Inside WSL, if that directory does not exist, `pin-vault` resolves `%LOCALAPPDATA%\pin-vault` via `cmd.exe` + `wslpath -u` and uses it when present.

## 9. Optional Desktop GUI (`pin-vault-gui`)

`pin-vault-gui` uses native Rust `eframe` and `egui` (`windows_subsystem = "windows"` in release builds) with zero WebView, Tauri, or browser engine dependencies.
See [docs/gui-design.md](gui-design.md) for the complete UX specification, user scenarios, visual tokens, and responsive layout rules.

### 9.1 Execution Modes

- **Mode 1 (`pin-vault-gui [--vault <path>]`):** Loads `MetaStore::list_entries` without a PIN, renders onboarding or the master-detail workspace, and prompts per action.
- **Mode 2 (`pin-vault-gui --prompt-pin [--title <text>] [--entries <n>]`):** Prompts for one masked PIN, writes `PIN\n` to `stdout`, exits `0` or `77`, and zeroizes buffers.
- **Mode 3 (`pin-vault-gui --unlock-on-logon [--vault <path>]`):** Serves `windows/install-logon-task.ps1`; closes after empty-vault notice or unlock success, and retains errors until dismissed.

### 9.2 Module Architecture

| Module | Responsibility |
| --- | --- |
| `cli` | Parses CLI flags and enforces mode exit contracts. |
| `errors` | Maps `CoreError` to non-secret messages and inspects outer-layer readiness via `probe_outer_layer_status`. |
| `icon` | Generates the procedural RGBA window icon, multi-size `.ico` bytes, and vector header emblem. |
| `state` | Implements `VaultUiState`, `PinPromptState`, `LogonState`, `ReceiverProbeCache`, `FieldErrors`, timers, and zeroization. |
| `theme` | Defines Dark and Light `ThemePalette` tokens and applies `ThemePreference` via `apply_theme`. |
| `widgets` | Provides hardened `TextEdit` helpers, badges, cards, error alerts, countdown bars, and receiver builders. |
| `manager_ui` | Renders the top header bar, empty-vault onboarding, filterable sidebar, detail workspace, and `VaultSettings` view. |
| `dialogs_ui` | Renders viewport-clamped modal flows (`Unlock`, `AddEntry`, `UpdateEntry`, `RemoveEntry`, `Repin`). |
| `prompts_ui` | Renders Mode 2 (`--prompt-pin`) and Mode 3 (`--unlock-on-logon`) prompt views. |
| `app` | Wraps `ManagerApp`, `PromptPinApp`, and `LogonUnlockApp` with `new_headless` constructors and `FrameLayoutReport` frame runners. |
| `main` | Configures native viewport dimensions and dispatches the selected CLI mode. |

Desktop integration assets live in `assets/pin-vault.svg` (scalable application icon) and `assets/pin-vault.desktop` (Linux desktop entry).

### 9.3 Memory Hygiene and Headless Geometry Testing

- Every sensitive `TextEdit` calls `clear_undoer()` on every frame.
- `clear_egui_sensitive_memory` purges `TextEditState` and stops text input on submit, step change, back, cancel, and exit.
- `View Secret` masks secrets by default, starts a `30s` timer (`SECRET_AUTO_CLEAR_DURATION`), and wipes the clipboard on timeout or close (`closing_after_wipe`).
- `render_manager_frame`, `render_prompt_frame`, and `render_logon_frame` run under `egui::Context::run` without a GPU or display server.
- Each headless frame returns a `FrameLayoutReport` verifying panel bounds, modal containment, non-overlapping regions, and zero clipped controls.
