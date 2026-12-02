# Contributing to CACode

Thanks for helping! CACode is free and open source (MIT OR Apache-2.0).

## Setup

```bash
git clone https://github.com/cecepazhar/cacode && cd cacode
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

## Rules

- **No `unwrap()` / `expect()` in production code** (denied by lint; tests may use them). Use `?` with `anyhow`/`thiserror`.
- Add a test for every behaviour change; do not disable tests or lints to make CI pass.
- Never commit keys, `.env`, or tokens.
- Conventional Commits (English): `feat:`, `fix:`, `refactor:`, `docs:`, `test:`, `chore:`.
- Keep PRs focused. Describe root cause first for bug fixes.
- CI must pass on Linux, macOS and Windows.

## Reporting bugs

Run `cacode doctor` and include its output, your OS and `cacode --version`. Security issues: see [SECURITY.md](SECURITY.md).
