# Architecture and Threat Model

`pin-vault` v3 is a local Rust workspace with zero network listeners, zero background daemons, and zero MCP surfaces.

## 1. Workspace and Acyclic Module DAG

| Crate | Path | Output | GUI Dependencies | Responsibility |
| --- | --- | --- | --- | --- |
| `pin-vault-core` | `crates/pin-vault-core` | Library | None | Cryptography, zeroizing memory, outer layers, atomic storage, and delivery. |
| `pin-vault-cli` | `crates/pin-vault-cli` | `pin-vault` | None | CLI parser, JSON metadata commands, terminal menus, and `--gui` delegation. |
| `pin-vault-gui` | `crates/pin-vault-gui` | `pin-vault-gui` | `eframe` / `egui` | Optional desktop vault manager, `--prompt-pin`, and `--unlock-on-logon`. |

`pin-vault-cli` uses pure-Rust cryptographic crates (`argon2`, `chacha20poly1305`, `aes`, `cbc`, `pbkdf2`, `sha2`, `hmac`, `rand`, `zeroize`, `base64`, `serde`, `serde_json`).
Platform FFI crates are target-gated so Linux `musl` builds omit Windows, macOS, and GUI crates.
Headless `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl` binaries link statically with zero `NEEDED` shared libraries.

### 1.1 `pin-vault-core` Module DAG

`pin-vault-core` enforces an acyclic dependency graph:

```text
meta, process, terminal -> error
paths -> error, process
memory -> error, meta, terminal
outer -> error, paths, process, memory
model -> error, memory, meta
crypto -> error, memory, meta, model
delivery -> error, process, memory, meta, model
storage -> error, process, memory, meta, model, crypto, outer
```

| Module | Responsibility |
| --- | --- |
| `error.rs` | Defines `ExitCode`, `CoreErrorKind`, and `CoreError` with `O(1)` kind mapping. |
| `process.rs` | Holds `WINDOWS_CREATE_NO_WINDOW`, `configure_no_window`, `resolve_executable`, `tokenize_receiver`, and `format_receiver_argv`. |
| `memory.rs` | Holds `PinBuffer`, `DerivedKey`, `SecretBytes`, `MAX_SECRET_BYTES`, `MAX_RECEIVERS`, and bounded readers. |
| `terminal.rs` | Holds `TerminalEchoGuard`, `TerminalRawGuard`, and `ConsoleVtGuard` TTY FFI guards. |
| `paths.rs` | Resolves vault directories across Unix, macOS, Windows, and WSL. |
| `outer.rs` | Implements `OuterLayer` wrappers and enforces `MAX_OUTER_BLOB_BYTES` (`4 MiB`). |
| `meta.rs` | Defines `SecretBinding`, `DeliveryPayloadMode`, `ATTR_LOGIN`, `ATTR_SERVICE`, `DEFAULT_SECRET_KEY`, and validators. |
| `model.rs` | Defines `SecretItem`, `ReceiverSpec`, `DecryptedRecord`, and `DeleteSecretPolicy`. |
| `crypto.rs` | Implements `pin-vault4` KDF, XChaCha20-Poly1305 AEAD, and v1/v2/v3 payload codecs. |
| `storage.rs` | Implements `encrypt_and_store_record`, atomic writes, `rename_secret`, `repin_all`, and rollback. |
| `delivery.rs` | Implements `plan_entry_delivery`, `deliver_plan`, `JsonBundleV1`, timeouts, and `DeliveryEvent`. |

## 2. Entry Layout and `pin-vault4` Binary Format

Each entity `<name>` must match `^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$`.
Each entity stores `1..=64` named secrets (`MAX_SECRETS_PER_ENTRY = 64`).
Each secret key defaults to `DEFAULT_SECRET_KEY = "default"` and matches `^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$` (`MAX_SECRET_KEY_BYTES = 64`).
Inside `$PIN_VAULT_HOME` (`0700` on Unix, user ACL on Windows), each entity stores two `0600` files:

1. `<name>.bin`: `OuterLayer::wrap(inner_envelope)`
2. `<name>.meta`: non-secret UTF-8 JSON sidecar

### 2.1 `pin-vault4` Envelope Header and AEAD

Before outer wrapping, `inner_envelope` starts with a fixed 59-byte header, followed by ciphertext and a 16-byte Poly1305 tag:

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

Pre-KDF checks run before Argon2id executes:

- `decrypt_entry` checks `fs::metadata(&bin_path)?.len() <= MAX_OUTER_BLOB_BYTES` (`4 MiB`) before `fs::read`.
- Envelope length must stay within `75..=1_048_576` bytes (`MAX_ENVELOPE_LEN = 1 MiB`).
- `magic`, `version`, `kdf_id`, and `aead_id` must match `pin-vault4` constants.
- `t_cost` must stay within `1..=64`, and `p_cost` must stay within `1..=16`.
- `m_cost_kib` must stay within `65536..=1_048_576` in production builds (or `1024..=1_048_576` with Cargo feature `test-seams`).

Key derivation computes a 32-byte key with `Argon2id(pin_bytes, salt, m_cost_kib, t_cost, p_cost)`.
Associated authenticated data (`AAD`) binds the header and entity name:

```text
AAD = header[0..59] || u16_le(entry_name.len()) || entry_name.as_bytes()
```

Any wrong PIN, modified header field, renamed `.bin` file, or tampered ciphertext returns `CoreError::AuthFailed` (exit code `77`).
No PIN or PIN hash touches disk.

### 2.2 Canonical Inner Payload (`PAYLOAD_VERSION_3`)

AEAD decryption produces a `Zeroizing<Vec<u8>>` payload frame.
`storage::encrypt_and_store_record` writes `PAYLOAD_VERSION_3` (`u8 = 3`) and `.meta` Schema 3.
Legacy write paths in `pin-vault-cli` and `pin-vault-gui` still call `encrypt_and_store_entry_receivers` with `EntryMetadata::new_v2` until migrated.
`parse_inner_payload` stays read-compatible with `PAYLOAD_VERSION_3` (`3`), `PAYLOAD_VERSION_2` (`2`), and `PAYLOAD_VERSION_1` (`1`).

- **`PAYLOAD_VERSION_3` (`u8 = 3`):**
  1. `secrets`: `u16_le(count)` (`1..=64`) items of `(key: len+utf8, value: len+bytes, note: len+utf8)`.
  2. `receivers`: `u16_le(count)` (`0..=256`, `MAX_RECEIVERS = 256`) items of:
     - `target`: `u32_le(len)` + UTF-8 target name
     - `argv`: `u16_le(argc)` items of `(u32_le(len), utf8_bytes)`
     - `tags`: `u16_le(tag_count)` items of `(u32_le(len), utf8_bytes)`
     - `binding_mode`: `u8` (`0` = `All`, `1` = `Keys(str_list)`)
     - `payload_mode`: `u8` (`0` = `Auto`, `1` = `Raw`, `2` = `JsonBundleV1`)
  3. `note`: `u32_le(len)` + single-line UTF-8 entity note (`0` bytes when absent).
- **`PAYLOAD_VERSION_2` (`u8 = 2`, read-compatible):** Decodes the single secret as key `"default"` and each receiver with `binding = Keys(["default"])` and `payload_mode = Auto`.
- **`PAYLOAD_VERSION_1` (`u8 = 1`, read-compatible):** Decodes legacy `receiver_argv`, single secret `"default"`, and `note` with `binding = Keys(["default"])` and `payload_mode = Auto`.

`MAX_SECRET_BYTES` is `65_536` bytes per secret.
`parse_inner_payload` checks each length prefix against remaining bytes before allocation.
Invalid payload framing, unknown `binding_mode`/`payload_mode` tags, or trailing bytes return `CoreError::AuthFailed` (exit code `77`).
During `unlock`, `pin-vault` reads `receivers` and bindings exclusively from this AEAD-verified payload.
Modifying `<name>.meta` never alters receiver execution.

### 2.3 M:N Bindings and Payload Modes

- `SecretBinding` serializes as `{"mode":"all"}` or `{"mode":"keys","keys":["..."]}` (non-empty unique existing keys).
- `DeliveryPayloadMode` serializes as `"auto"`, `"raw"`, or `"json"` (`#[serde(rename = "json")]` on `JsonBundleV1`).
- `Auto` selects `Raw` for 1 bound secret and `JsonBundleV1` for more than 1 bound secret.
- Combining `(SecretBinding::All, DeliveryPayloadMode::Raw)` is rejected at write time with `CoreError::InvalidInput` (exit `64`).

## 3. Memory and Terminal Hygiene

- `PinBuffer`, `DerivedKey`, `SecretBytes`, `SecretItem`, and `DecryptedRecord` wrap sensitive fields in `Zeroizing` or `ZeroizeOnDrop`.
- Secret-bearing types implement `Debug` to output `"[REDACTED]"`.
- Bounded stream readers pre-allocate `Zeroizing<Vec<u8>>` (`65537` bytes for `--stdin`, exact pre-computed size for base64).
- Pipe PIN readers (`--gui` and `PIN_VAULT_INPUT_FD`) read byte-by-byte without `BufReader`.
- `TerminalEchoGuard`, `TerminalRawGuard`, and `ConsoleVtGuard` live in `terminal.rs` and restore modes in `Drop`.

## 4. Platform Outer Layers (`OuterLayer`)

`DefaultOuterLayer` selects the machine-bound outer wrapper in this order:

1. **`PIN_VAULT_WRAP`:** Spawns `"$PIN_VAULT_WRAP" wrap` or `unwrap` directly without a shell and streams via `stdin`/`stdout`.
2. **Windows (`cfg(target_os = "windows")`):** Calls Win32 `CryptProtectData` and `CryptUnprotectData` (`CRYPTPROTECT_UI_FORBIDDEN`, `CurrentUser`) via `windows-sys`.
3. **WSL on Linux:** Invokes `powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass` with base64 DPAPI `Protect`/`Unprotect` (`CurrentUser`).
4. **macOS (`cfg(target_os = "macos")`):** Uses `security-framework` with `(service = PIN_VAULT_KEYCHAIN_SERVICE || "pin-vault", account)` and wraps blobs with `AES-256-CBC` and `PBKDF2-HMAC-SHA256`.
5. **Native headless Linux (no `PIN_VAULT_WRAP`, not WSL):** Exits `69` with `PIN_VAULT_WRAP` setup instructions.

## 5. Atomic Storage, Referential Integrity, and Fault Injection

- **Target v3 writer:** `storage::encrypt_and_store_record` writes the v3 wire format and `.meta` Schema 3.
- **Legacy writers:** Current `pin-vault-cli` (`commands.rs`) and `pin-vault-gui` (`worker.rs`, `state.rs`) paths still use `encrypt_and_store_entry_receivers` and `EntryMetadata::new_v2`.
- **Single-entry write:** Writes `.<name>.<pid>.<rand>.bin.tmp` and `.meta.tmp` (`0600`), calls `sync_all()`, verifies `.bin.tmp` is non-empty, renames both files, and `fsync`s the vault directory on Unix.
- **Removal (`remove`):** Verifies the PIN and decrypts `<name>.bin`, removes `.bin` and `.meta`, and `fsync`s the directory.
- **Batch rewrite (`repin_all`):**
  1. Aborts if stale `.*.bak` files exist in `$PIN_VAULT_HOME`.
  2. Decrypts all target entries in memory before writing.
  3. Preserves `attributes` and `SecretMetadata` from existing `.meta` files, or reconstructs keys/receivers from `.bin` if `.meta` is missing.
  4. Stages `.tmp` files, calls `sync_all()`, and re-decrypts every staged `.bin.tmp` with the target PIN.
  5. Backs up originals to `.bak`, renames `.tmp` files into place, rolls back on failure, removes `.bak`, and `fsync`s.
- **Referential integrity:**
  - Deleting the last secret of an entity fails with `CoreError::InvalidInput` (exit `64`).
  - `DeleteSecretPolicy::Reject` (default) returns `CoreError::ReferentialIntegrity { secret_key, affected_receivers }` (exit `64`).
  - `DeleteSecretPolicy::UnlinkOnly` removes the secret key from receiver bindings without deleting receivers.
  - `DeleteSecretPolicy::CascadeRemoveReceivers` removes affected receivers (used by CLI `--remove-secret --force` and confirmed GUI removal).
  - `rename_secret` atomically updates `SecretBinding::Keys` and `SecretMetadata`.

When compiled with Cargo feature `test-seams`, `FaultHook` and `PIN_VAULT_TEST_FAULT` inject failures mid-`store` and mid-`repin`.
Production builds omit `test-seams` and ignore test fault variables.

## 6. Metadata Sidecars, JSON Contracts, and Delivery

### 6.1 Sidecar `<name>.meta` (Schema 3 and Schema-2 Compatibility)

Schema 3 adds public entity `attributes` (`BTreeMap<String, String>`, up to `32` entries, key `^[a-z0-9._-]{1,64}$`, value `1..=256` bytes) and `secrets` metadata without any secret values or notes.
`pin_vault_core::meta` exports canonical attribute constants:

- `ATTR_LOGIN = "login"`
- `ATTR_SERVICE = "service"`

Sites and services are plain attributes, never `ReceiverSpec` entries, and never execute during `unlock`.

```json
{
  "schema": 3,
  "format": "pin-vault4",
  "receiver_present": true,
  "kind": "token",
  "description": "CI runner credentials",
  "tags": ["ci"],
  "expects": "PAT token on stdin",
  "attributes": {
    "service": "github.example",
    "login": "ci-bot"
  },
  "secrets": [
    {
      "key": "default",
      "kind": "token",
      "description": "Primary token",
      "tags": ["ci"],
      "expects": "PAT token on stdin"
    }
  ],
  "receivers": [
    {
      "target": "host-eu",
      "command": "/usr/local/bin/runner unlock --stdin",
      "tags": ["ci"],
      "binding": { "mode": "keys", "keys": ["default"] },
      "payload_mode": "auto"
    }
  ]
}
```

Each entry in `receivers` is a read-only `ReceiverMetadata` display copy.
For legacy Schema-2 v1 files (`receiver_present == Some(true)` and empty `receivers`), the parser synthesizes one `ReceiverMetadata` (`Keys(["default"])`, `Auto`) and one `SecretMetadata` (`key: "default"`).
Missing or malformed `.meta` files report `null` counts (`secret_count: null`, `receiver_count: null`, `deliverable: null`) without failing `list`.

### 6.2 CLI v3 and `list --json` (`version: 3`)

- **Addressing:** `<entity>` or `<entity>/<key>` (`/` is forbidden inside entity names).
- **Entity flags:** `--login`, `--service`, `--attr <k=v>`.
- **Delivery and binding flags:** `--delivery-format <auto|raw|json>`, `--link <key>:<target>`, `--unlink <key>:<target>`, `--link-all <target>`.
- **Lifecycle flags:** `--remove-secret <key> [--force]`, and `update --receiver-target <name>` to rename unnamed legacy receivers before `--link`/`--unlink`.
- **Compact `list --json`:** Exits `0` without unwrapping `.bin` or prompting for a PIN. Returns `{"version":3,"vault_exists":<bool>,"entry_count":<n>,"entries":[...]}` sorted by `name` in ASCII byte order.
- **Links projection:** `links` lists `{"secret_key":"...","receiver_target":"..."}` sorted by `(secret_key, receiver_target)`.
- `pin-vault status` is removed and exits `64`.

### 6.3 Multi-Secret Delivery Protocol (`delivery.rs`)

- **Planner:** `plan_entry_delivery(entry_name, entry_tags, secret_tags_by_key, record, filter)` returns `Result<DeliveryPlan, CoreError>`.
  - Filters (`--target`, `--tag`, `--secret`) select receivers; each selected `N->1` receiver gets its full authenticated secret set.
  - `--tag` uses `.meta` `secret_tags_by_key` hints under the same trust boundary as `entry_tags`.
- **Executor:** `deliver_plan(&plan, options, &mut on_event)` returns `Vec<ReceiverDeliveryResult>`.
  - `DeliveryOptions::cli()` uses `timeout: None`; `DeliveryOptions::gui()` uses `timeout: Some(60s)`.
  - `DEFAULT_MAX_OUTPUT_BYTES` is `262_144` bytes (`256 KiB`).
  - `DeliveryEvent` emits `Started`, `Output`, `OutputTruncated`, and `Finished`.
- **Formats on `stdin`:**
  - `Raw`: streams raw bytes of a single secret.
  - `JsonBundleV1`: emits compact UTF-8 JSON with ASCII-sorted keys:
    `{"schema":1,"entry":"<name>","target":"<target>","secrets":{"<key>":{"encoding":"utf8|base64","value":"..."}}}`.
    Base64 encoding writes directly into `Zeroizing` buffers and wipes them before `child.wait()`.
- **Accounts and failures:**
  - Entities without executable receivers return `SkipReason::NoExecutableReceivers`, spawn 0 processes, exit `0` without `--target`, and exit `66` when an explicit `--target` matches nothing.
  - Delivery continues across remaining receivers when one fails; any spawn error, `EPIPE`, timeout, or non-zero exit returns exit `1`.
  - Timeouts terminate the process group / Job Object without blocking on inherited pipes and return `CoreError::ReceiverTimedOut`.

### 6.4 `CoreErrorKind` and Exit Codes

`CoreError::kind()` returns `CoreErrorKind` in `O(1)` time without substring matching:

| `CoreErrorKind` | Exit Code | Meaning |
| --- | --- | --- |
| `InvalidInput` | `64` | Usage error, invalid name/flag/key, PIN policy error, duplicate entry, or `(All, Raw)` binding. |
| `ReferentialIntegrity` | `64` | Secret removal blocked by bound receivers under `DeleteSecretPolicy::Reject`. |
| `NotFound` | `66` | Missing entry, empty vault, or empty filter match. |
| `OuterLayer` | `69` | Outer layer missing, locked, or failed (or GUI binary/display unavailable). |
| `AuthFailed` | `77` | Wrong PIN, AEAD verification failure, invalid inner payload framing, or cancelled prompt. |
| `ReceiverFailed` | `1` | Receiver spawn, `stdin`, or non-zero exit failure. |
| `ReceiverTimedOut` | `1` | Receiver execution exceeded configured timeout. |
| `Io` | `1` | Unexpected local filesystem or I/O error. |

## 7. Windows and WSL Vault Path Resolution

`resolve_vault_dir` selects the vault directory in this order:

1. `PIN_VAULT_HOME` when set and non-empty.
2. On Windows, `--wsl-distro <name>` or `PIN_VAULT_WSL_DISTRO`: queries WSL `$HOME` and maps to `\\wsl.localhost\<distro>\<home_rel>\.local\share\pin-vault`.
3. On Windows without WSL targeting: `%LOCALAPPDATA%\pin-vault`.
4. On Unix: `$HOME/.local/share/pin-vault`. Inside WSL, falls back to `%LOCALAPPDATA%\pin-vault` via `cmd.exe` + `wslpath -u` when the Unix path does not exist.

## 8. Optional Desktop GUI (`pin-vault-gui`)

`pin-vault-gui` uses native Rust `eframe` and `egui` (`windows_subsystem = "windows"` in release builds) with zero WebView, Tauri, or browser dependencies.

### 8.1 Execution Modes

- **Mode 1 (`pin-vault-gui [--vault <path>]`):** Loads `MetaStore::list_entries` without a PIN and opens the Tactile Vault workspace.
- **Mode 2 (`pin-vault-gui --prompt-pin [--title <text>] [--entries <n>]`):** Prompts for one masked PIN, writes `PIN\n` to `stdout`, exits `0` or `77`, and zeroizes buffers.
- **Mode 3 (`pin-vault-gui --unlock-on-logon [--vault <path>]`):** Serves logon unlock workflows, closes on empty-vault notice or success, and retains errors until dismissed.

### 8.2 Module Architecture

| Module | Responsibility |
| --- | --- |
| `cli.rs` | Parses GUI flags and enforces mode exit contracts. |
| `errors.rs` | Maps `CoreError::kind()` exhaustively to non-secret UI messages and probes outer-layer status. |
| `icon.rs` | Generates the RGBA window icon, `.ico` bytes, and header emblem. |
| `output_model.rs` | Leaf module holding `OutputLine` and `OutputFilter` (no widget dependencies). |
| `layout_report.rs` | Leaf module holding `FrameLayoutReport` (breaks screen/app cycle). |
| `state.rs` | Hosts shared `VaultUiState` and re-exports state submodules. |
| `state/forms.rs` | Manages Add/Edit/Repin form state, validation, and `FieldPatch` updates. |
| `state/viewed.rs` | Tracks revealed secrets, 30-second auto-clear timers, and clipboard wipe state. |
| `state/unlock.rs` | Tracks unlock target selection, delivery output lines, and progress state. |
| `state/actions.rs` | Dispatches vault actions through `worker.rs` and handles result events. |
| `worker.rs` | Executes core calls off the UI thread with a `WorkerRunner` test seam. |
| `update_check.rs` | Launches update checks via `app.rs` intents using `pin_vault_core::process::configure_no_window`. |
| `kit/*` | Provides design tokens (`tokens.rs`), vector icons (`icons.rs`), and reusable widgets (`primitives.rs`). |
| `screens/*` | Renders `home.rs`, `inspector.rs`, `modals_entry.rs`, `modals_unlock.rs`, `prompts.rs`, and `settings.rs`. |
| `app.rs` | Wraps `ManagerApp`, `PromptPinApp`, and `LogonUnlockApp` with headless frame runners. |
| `main.rs` | Configures native viewport dimensions and dispatches the selected CLI mode. |

### 8.3 Two-Tab Tactile Vault IA and Stitch Screens

Under the hood, both tabs share one `pin-vault-core` entity schema:

- **Tabs:** `[ Secrets | Logins ]` with a global search bar across both tabs.
  - **`Logins`:** Entities with `attributes.contains_key("service") || attributes.contains_key("login")`.
  - **`Secrets`:** All remaining single and composite entities.
  - Hybrid entities containing both login attributes and receivers appear in `Logins` and still display their `Receivers` section in the inspector.
- **`Unlock all` actions:** A global `Unlock all` button sits in the window header, and composite entities show a local `Unlock all` button beside `Lock`.
- **Progressive `+ Add (Secret)` disclosure:** Defaults to 1 secret -> 0..1 receiver, expands to `1->N`, `N->1`, and `M:N` with `Send:` binding chips when both counts reach 2 or more.
- **Account inspector (`Logins`):** Shows plain `Site / Service` and `Login / Email` with `Copy`, plus masked `Password` with `Show / Copy Password (PIN)`.

The Stitch project defines 6 desktop screens (`1280x884`, Option B — Tactile Vault):

1. `Secrets Tab & Composite Inspector (Unlocked)`
2. `Logins Tab & Work Account Inspector (Locked)`
3. `+ Add Modal — Secret Default (1 secret -> 1 receiver)`
4. `+ Add Modal — Secret (ci-runners)` (M:N with `Send:` chips)
5. `+ Add Modal — Login (github-work)`
6. `+ Add Modal — Confirm with Vault PIN`

### 8.4 Memory Hygiene and Architecture Lint

- Sensitive `TextEdit` controls call `clear_undoer()` every frame.
- `clear_egui_sensitive_memory` purges `TextEditState` on submit, step change, cancel, and exit.
- `View Secret` masks secrets by default, starts a 30-second auto-clear timer, and wipes the clipboard on timeout or close.
- `ui_arch_lint.rs` blocks `crate::kit::` imports in `worker.rs` and `crate::app::` imports in `screens/`.
- Headless frame runners produce `FrameLayoutReport` checks verifying panel bounds, modal containment, and zero clipped controls.
