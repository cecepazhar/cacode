# Self-update

```bash
cacode update --check   # report current vs latest, no download
cacode update           # download, verify SHA-256, replace the running binary
cacode update --force   # reinstall even when versions match
```

Source: latest GitHub release of `cecepazhar/cacode`.
Asset matching uses the Rust target triple:

| Platform | Asset suffix |
|---|---|
| Linux x86_64 | `x86_64-unknown-linux-gnu.tar.gz` |
| Linux arm64 | `aarch64-unknown-linux-gnu.tar.gz` |
| macOS arm64 | `aarch64-apple-darwin.tar.gz` |
| macOS x86_64 | `x86_64-apple-darwin.tar.gz` |
| Windows x86_64 | `x86_64-pc-windows-msvc.zip` |

Safety:

- The release's `<asset>.sha256` is mandatory; a missing checksum aborts.
- The archive must contain a file named `cacode` (or `cacode.exe`).
- Replacement uses `self-replace`, so the running process keeps a valid handle.
- If anything fails, download the archive manually from
  <https://github.com/cecepazhar/cacode/releases> and replace the binary.
- Cargo installs are not auto-updated by this command; use `cargo install --path`
  or the npm package instead.
