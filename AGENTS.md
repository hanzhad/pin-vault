# Agent Rules (hanzhad/pin-vault)

## Scope and Security Boundary

- **Strict local CLI and optional GUI:** `pin-vault` is strictly a local CLI tool with an optional `pin-vault-gui` companion.
- **Zero network surface:** Never open network ports or start background servers or daemons.
- **No MCP surface:** Never add an MCP server, `mcp/` directory, `plugin/` bundle, or MCP installer.
- **No secret leakage:** Never write secrets, notes, or PINs to `.meta` sidecars, `list --json`, or `status --json`. Treat `receiver_command` in `.meta` as a read-only display copy; `unlock` executes only the authenticated `receiver_argv` from `.bin`.
- **Headless CLI isolation:** Never add `pin-vault-gui`, `eframe`, `egui`, X11, or Wayland dependencies to `pin-vault-cli` or `pin-vault-core`.

## Workflow and Commits

- Work on a feature branch and open a pull request after local checks pass.
- Use Conventional Commits (`feat:`, `fix:`, `chore:`, `docs:`, `test:`).
- Apply ASD-STE100 controlled technical prose across docs, comments, commit messages, and PR text:
  - State one idea per sentence.
  - Use active voice and imperative steps (`<= 20` words for steps, `<= 25` words for descriptions).
  - Use one term per concept and omit filler words.

## Portability and File Rules

- Keep runtime targets compatible across `Linux / VPS` (including static `musl`), `macOS`, `Windows`, and `WSL`.
- Keep `pin-vault-cli` free of C toolchains (`openssl-sys` and `ring` are forbidden) and external runtime binaries.
- Encode all text files as UTF-8 without BOM and LF (`\n`) line endings.
- Gate test-only KDF overrides and fault injection strictly behind `#[cfg(feature = "test-seams")]`.

## Verification and Public Safety

Run these commands before committing or opening a PR:

```sh
cargo test --workspace --features test-seams --locked
cargo clippy --workspace --all-targets --features test-seams --locked -- -D warnings
cargo build -p pin-vault-cli --features test-seams --locked
PIN_VAULT_BIN="$PWD/target/debug/pin-vault" bash tests/test-pin-vault.sh
python3 -m unittest discover -s tests -v
python3 scripts/scan.py --tree .
python3 scripts/scan.py --history
PIN_VAULT_HOME=/tmp/pv-smoke ./target/debug/pin-vault status --json
```

Never commit tokens, credentials, personal emails, cross-repo issue references, or host-specific home paths.
