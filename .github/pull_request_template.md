## What & why (root cause first for fixes)

## Checklist
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test --workspace`
- [ ] No unwrap/expect in production code, no secrets
