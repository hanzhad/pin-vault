# Agent Rules (hanzhad/pin-vault)

## Scope and Security Boundary

- **Strict CLI-only product:** `pin-vault` is strictly an owner-TTY CLI tool.
- **No MCP surface:** Never add an MCP server, `mcp/` directory, `plugin/` bundle, or MCP installer.
- **No secret leakage:** Never write secrets, notes, PINs, or receiver commands to `.meta` sidecars or `status --json` output.

## Workflow and Commits

- Work on a feature branch and open a pull request after local checks pass.
- Use Conventional Commits (`feat:`, `fix:`, `chore:`, `docs:`, `test:`).
- Apply ASD-STE100 controlled technical prose across docs, comments, commit messages, and PR text:
  - State one idea per sentence.
  - Use active voice and imperative steps (`<= 20` words for steps, `<= 25` words for descriptions).
  - Use one term per concept and omit filler words.

## Portability and File Rules

- Keep runtime code compatible with POSIX `sh` and `bash` (`>= 3.2`) across `Linux / VPS`, `macOS`, and `Windows/WSL`.
- Keep runtime dependencies minimal: `bash` (`>= 3.2`), `openssl`, `awk`, `base64`, and Python 3 stdlib for tests and `scripts/scan.py`.
- Never use GNU-only flags (`sed -i`, `stat -c`, `readlink -f`) in shipped scripts.
- Encode all text files as UTF-8 without BOM and LF (`\n`) line endings.

## Verification and Public Safety

Run these commands before committing or opening a PR:

```sh
bash tests/test-pin-vault.sh
python3 -m unittest discover -s tests -v
python3 scripts/scan.py --tree .
python3 scripts/scan.py --history
PIN_VAULT_HOME=/tmp/pv-smoke ./pin-vault status --json
```

Never commit tokens, credentials, personal emails, cross-repo issue references, or host-specific home paths.
