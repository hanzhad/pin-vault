# `pin-vault-gui` UX and UI Design

## 1. Scope and Security Model

`pin-vault-gui` is an optional local desktop companion for `pin-vault`.
It reads and updates the local vault directory with zero network ports, zero background servers, and zero MCP surfaces.
The GUI crate uses native Rust `eframe` `0.31.1` and `egui` `0.31.1`.
Browser engines, WebView backends, and Tauri are forbidden across `Cargo.toml`, `Cargo.lock`, and all source files.
`pin-vault-core` and `pin-vault-cli` remain free of GUI, OpenGL, X11, and Wayland dependencies.

Every secret, PIN, and decrypted note stays inside `Zeroizing`, `PinBuffer`, or `SecretBytes` memory.
Sensitive `egui::TextEdit` widgets clear undo history on every frame.
The GUI never writes secrets, notes, or PINs to `.meta` sidecars, tooltips, error banners, or logs.
Only Mode 2 (`--prompt-pin`) writes the entered PIN to `stdout` for `pin-vault unlock --gui`.
During `unlock`, `pin-vault-gui` executes only AEAD-verified `receiver_argv` from `<name>.bin`.
The `receiver_command` field in `<name>.meta` is an unauthenticated display copy.

## 2. Information Architecture and Navigation

Mode 1 (`ManagerApp`) uses two top-level views defined by `ManagerView`:

- `ManagerView::Entries`: Displays empty-vault onboarding when `entries` is empty, or the master-detail workspace when entries exist.
- `ManagerView::VaultSettings`: Displays vault diagnostics, outer-layer readiness, clipboard controls, maintenance actions, and theme selection.

### 2.1 Top Header Bar

The top header bar remains visible across both views in Mode 1.
The left side displays the application title, an entry-count pill, and an outer-layer status pill.
Hovering over the vault path badge shows the full vault directory path.
The right side provides three primary controls:

- `+ Add Secret`: Opens the guided two-step `AddEntry` modal.
- `Unlock All`: Opens the `Unlock` modal with `UnlockScope::All` when at least one entry exists.
- `Vault & Settings` (or `<- Back to Entries`): Switches between `ManagerView::Entries` and `ManagerView::VaultSettings`.

When `<vault_dir>/update-check.json` reports a newer release, a dismissible update banner appears below the header bar.
The GUI checks the cache on startup and runs `pin-vault-update --check` in a background thread only when the cache is missing or older than 24 hours.
Clicking `Update` spawns `pin-vault-update` and closes the window so the installer can replace `pin-vault-gui`.
Set `PIN_VAULT_NO_UPDATE_CHECK=1` to disable background update checks.

### 2.2 Master-Detail Workspace

When entries exist in `ManagerView::Entries`, the window splits into two scrollable panels:

- **Left Sidebar (`SidePanel::left`)**: Default width `248 px`, minimum `210 px`, and maximum `320 px` (capped at 38% of window width). Contains search input with clear (`×`) button, tag dropdown, kind dropdown, `Unlock by Tag...`, and entry cards.
- **Right Detail Workspace (`CentralPanel`)**: Displays the selected entry hero card, metadata cards, active viewed secret card, and last unlock delivery report card.

## 3. Visual Hierarchy and Design Tokens

`ThemePreference` supports `System` (default), `Light`, and `Dark` palettes in `theme.rs`.
`apply_theme` derives the initial palette from system dark mode when `ThemePreference::System` is active.
All text and surface pairs meet WCAG AA contrast (`>= 4.5:1`).

### 3.1 Semantic Color Tokens

- **Surfaces**: `bg_canvas`, `bg_sidebar`, `bg_card`, `bg_elevated`, `bg_input`, `border_subtle`, `border_strong`.
- **Text**: `text_primary`, `text_secondary`, `text_muted`.
- **Status and Accents**: `accent_primary`, `accent_text`, `success`, `warning`, `danger`, `info`, paired with tinted `*_bg` and readable `*_fg` badge colors.

### 3.2 Spacing and Typography Scale

- **Grid**: `4 px` base spacing unit, `16 px` card inner margin, and `12 px` section gap.
- **Controls**: `30 px` to `34 px` control height with `6 px` to `8 px` corner radius.
- **Page Title**: `20 px` semibold.
- **Section Heading**: `15 px` semibold.
- **Body Text**: `13.5 px` regular.
- **Caption and Badge**: `11.5 px` to `12 px`.
- **Monospace**: `13 px` for secrets, receiver commands, and vault paths.

## 4. User Scenarios

### Scenario 1: First-Run and Empty Vault Onboarding

1. Open `pin-vault-gui` against an empty or missing vault directory.
2. Read the centered onboarding card inside a vertical `ScrollArea`.
3. Review the three security rules: one Vault PIN plus machine outer layer, shell-free `stdin` receiver delivery, and `30s` auto-clear.
4. Check the non-blocking outer-layer readiness indicator from `probe_outer_layer_status`.
5. On `headless-linux` without `PIN_VAULT_WRAP`, follow the warning banner guidance to configure `PIN_VAULT_WRAP` before saving secrets.
6. Click `+ Create First Secret` to open `AddEntry`, or click `Refresh Vault` or `Vault & Settings`.

### Scenario 2: Vault List, Search, and Filtering

1. Type in the sidebar search box to filter entries by name, description, kind, tags, expects, or receiver target.
2. Select a tag or kind from the dropdown filters to narrow the list.
3. Click the clear (`×`) button or `Reset Filters` to clear all active filters.
4. Inspect each entry card for its name, format badge (`v4`), and receiver chip (`Receiver` or `Secret only`).
5. Check the optional kind chip and wrapped tag chips on each card.
6. Select an entry card to display its non-secret metadata in the detail workspace.

### Scenario 3: Inspect Metadata, View Secret, Copy, Auto-Hide, and Unlock Delivery

1. Review the selected entry hero card, tags, description, receiver target, expects, and `.meta` display copy of the receiver command.
2. Click `View Secret` and enter the Vault PIN in the prompt modal.
3. View the decrypted secret card in its masked default state (`•••••••• (N bytes)`) with a live `30s` countdown bar.
4. Click `Reveal` to inspect the UTF-8 secret and reset the `30s` timer, or click `Hide` to mask it again.
5. Click `Copy Secret` to copy a UTF-8 secret and start a separate `30s` clipboard auto-clear countdown.
6. Notice that binary non-UTF-8 secrets disable `Copy Secret` with an explanation.
7. Click `Clear Now` to zeroize the viewed secret immediately, or wait for automatic `30s` clearance.
8. Click `Unlock & Deliver` on any selected entry to verify `.bin` and execute its AEAD-verified `receiver_argv`.
9. Review the dismissible Last Unlock Delivery Report card showing `Delivered`, `Skipped (no receiver)`, or `Failed` status per entry.

### Scenario 4: Add New Secret (`AddEntry` Guided 2-Step Modal)

1. Click `+ Add Secret` to open Step 1 (`Entry Details`) in a viewport-clamped modal.
2. Enter a unique entry name matching `^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$`.
3. Enter the secret value in the masked input with optional eye toggle and live `N / 65536 bytes` counter.
4. Enter an optional single-line note (`\n` rejected inline).
5. Select `Secret only (no receiver)` or `Deliver to command on stdin` via `ReceiverMode` and optional `ReceiverPreset` chips.
6. Inspect the live tokenized `argv` preview and the cached `ReceiverProbeCache` executable readiness hint.
7. Fill optional metadata fields (`Kind` quick chips, comma-separated `Tags`, `Description` `<= 256` bytes, `Expects`, `Receiver target`).
8. Fix any per-field inline validation messages from `FieldErrors` and click `Continue to PIN ->`.
9. On Step 2 (`Protect with Vault PIN`), enter the existing Vault PIN or set a new `>= 6`-character PIN.
10. Click `Save Entry` to store the entry, `<- Back` to edit Step 1, or `Cancel` to clear inputs.

### Scenario 5: Edit Secret, Receiver, Note, and Metadata (`UpdateEntry` Guided 2-Step Modal)

1. Select an entry and click `Edit` to open Step 1 with pre-filled metadata.
2. Toggle `Rotate Secret Value`, `Change Receiver Command`, or `Replace Note` only for fields you want to overwrite.
3. Verify the live tokenized `argv` preview and inline `FieldErrors` before clicking `Continue to PIN ->`.
4. Enter the Vault PIN on Step 2 and click `Update Entry`.
5. Keep the modal on Step 2, clear the PIN buffer, and display a friendly error if the PIN is wrong.

### Scenario 6: Delete Secret (`RemoveEntry` Safe 2-Step Confirmation)

1. Select an entry and click `Delete` to open Step 1.
2. Read the danger warning naming `<entry_name>`, `<entry_name>.bin`, and `<entry_name>.meta`.
3. Check the explicit confirmation checkbox and click `Continue ->`.
4. Enter the Vault PIN on Step 2 and click `Delete Entry`.
5. Confirm that deleting a currently viewed entry clears `viewed_secret` immediately.

### Scenario 7: Batch Unlock (`Unlock` Modal)

1. Click `Unlock All`, `Unlock & Deliver`, or `Unlock by Tag...` to open the `Unlock` modal.
2. For `UnlockScope::ByTag`, click an existing tag chip or type a tag name and verify the live `N matching entries` count.
3. Enter the Vault PIN and submit to decrypt and deliver matching entries in ASCII order.

### Scenario 8: Vault Settings, Diagnostics, and Repin (`VaultSettings`)

1. Click `Vault & Settings` in the header to open `ManagerView::VaultSettings`.
2. Inspect the Vault Diagnostics card for the vault path, entry count, active outer layer, and offline posture.
3. Monitor active secret and clipboard countdowns, or click `Wipe Clipboard & Clear Secret` (`wipe_clipboard_now`).
4. Click `Repin Vault` to open the three-field `Repin` modal and atomically re-encrypt all entries under a new PIN.
5. Click `Refresh Metadata` to reload `.meta` files from disk without a PIN.
6. Switch the theme selector between `System`, `Light`, and `Dark`.

### Scenario 9: CLI Subprocess Prompts (`--prompt-pin` and `--unlock-on-logon`)

Both auxiliary windows share `ThemePalette` and `widgets.rs` styling, shield headers, auto-focused masked PIN inputs, and `Enter`/`Esc` shortcuts:

- **`PromptPinApp` (`--prompt-pin`)**: Opens at `400 x 230` (minimum `360 x 200`) and shows `title` plus optional entry count. It writes `PIN\n` to `stdout` and exits `0` on submit or `77` on cancel.
- **`LogonUnlockApp` (`--unlock-on-logon`)**: Opens at `460 x 260` (minimum `360 x 200`) and closes after `1500 ms` on empty vaults. It shows `Attempt X of 3` during PIN prompts and keeps errors open until dismissed.

## 5. Responsive Layout and Zero-Overlap Rules

- Manager default window size is `960 x 620` logical points with minimum `700 x 440`.
- Prompt and logon windows enforce a `360 x 200` minimum size.
- Every primary panel and modal wraps its body in `egui::ScrollArea::vertical()` so content never clips at minimum dimensions.
- Toolbars, badge groups, and action rows use `horizontal_wrapped()` or `Label::wrap()`.
- Modal windows clamp maximum dimensions to `ctx.screen_rect().size() - Vec2::splat(32.0)`.

## 6. Clipboard, Secret Auto-Clear, and Memory Hygiene

- Viewed secrets auto-clear `30s` (`SECRET_AUTO_CLEAR_DURATION`) after decryption.
- Clicking `Reveal` resets the `30s` deadline from the current timestamp.
- Copying a secret starts a separate `30s` clipboard auto-clear timer (`clipboard_clear_at`).
- Expiring timers, clicking `Wipe Clipboard & Clear Secret`, or closing the window emits a clipboard wipe (`ctx.copy_text(String::new())`).
- When closing with a dirty clipboard, `ManagerApp` cancels the initial close request (`closing_after_wipe`), wipes the clipboard, and closes on the next frame.
- `clear_egui_sensitive_memory(ctx)` purges `TextEditState` and stops text input on every submit, step change, back action, cancel, and exit.
- `secret_revealed` and `pin_revealed` flags reset to `false` on step change, validation error, submit, back, and close.

## 7. Error States and Non-Secret Diagnostics

`errors.rs` translates `CoreError` variants into concise, actionable, non-secret strings via `friendly_error_message`:

- `CoreError::AuthFailed`: Reports `"Incorrect PIN, or the entry file was tampered with or created on another machine."` (or prompts for a PIN when empty).
- `CoreError::OuterLayer` on `headless-linux`: Instructs the user to configure `PIN_VAULT_WRAP` to a wrapper executable and retry.
- `CoreError::OuterLayer` (general): Summarizes the non-secret platform failure cause.
- `CoreError::InvalidInput`: Maps field failures to actionable guidance. Covers entry name rules, `65536`-byte secret limit, `256`-byte description limit, single-line notes, tag/kind syntax, and missing receiver binaries.
- `CoreError::NotFound`: Reports that the entry, match set, or vault resource was not found.
- `CoreError::Io`: Reports storage I/O failure and advises checking permissions or disk space.
- `CoreError::ReceiverFailed`: Reports `"Receiver for '<entry>' exited with status <code>."` (or signal termination) without exposing secret bytes.

`probe_outer_layer_status` inspects only `outer.layer_name()` and non-secret environment variables (`PIN_VAULT_WRAP`).
It never calls `OuterLayer::wrap` or `OuterLayer::unwrap`.

## 8. Application Icon and Desktop Integration

`crates/pin-vault-gui/src/icon.rs` renders the PinVault shield emblem in pure Rust without binary asset files.
`app_icon_data()` generates a `64x64` antialiased RGBA icon for `ViewportBuilder::with_icon` across all three GUI modes.
`encode_ico_bytes()` produces multi-size Windows `.ico` data (`16`, `32`, `48`, `64`), and `draw_brand_emblem()` paints matching in-app headers.
`crates/pin-vault-gui/build.rs` generates and links a Windows resource icon during Windows builds when `rc.exe` or `windres` exists.

The `assets/` directory provides text-only desktop integration files:

- `assets/pin-vault.svg`: Scalable vector shield emblem with cobalt, white keyhole, and emerald status colors.
- `assets/pin-vault.desktop`: Standard Linux desktop entry targeting `pin-vault-gui` and `Icon=pin-vault`.

`windows/install.ps1` writes `pin-vault.ico` into the install directory and assigns it to the Start Menu shortcut.
Pass `-DesktopShortcut` to create a Desktop shortcut with the same icon.
Pass `-Uninstall` to remove both shortcuts and the icon.
