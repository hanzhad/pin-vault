# Contributing

- Write a failing test first, then implement the behavior.
- Keep one behavior per pull request so reviewers can inspect and revert changes cleanly.
- Follow ASD-STE100 controlled technical prose in docs, comments, and commit messages.
- Encode all text files as UTF-8 without BOM and LF (`\n`) line endings.
- Run the full Rust, shell, Python, and public-safety checks before pushing:

  ```sh
  cargo test --workspace --features test-seams --locked
  cargo clippy --workspace --all-targets --features test-seams --locked -- -D warnings
  cargo build -p pin-vault-cli --features test-seams --locked
  PIN_VAULT_BIN="$PWD/target/debug/pin-vault" bash tests/test-pin-vault.sh
  python3 -m unittest discover -s tests -v
  python3 scripts/scan.py --tree .
  python3 scripts/scan.py --history
  ```

- Verify `cargo tree -p pin-vault-cli` contains zero GUI crates when modifying dependencies.
- Set `SCAN_DENY_FILE` or pass `--deny-file` if you keep a local deny list of private terms.
- Use a GitHub no-reply email address for commits.
