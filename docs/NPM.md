# npm installation

```bash
npm install -g @cecepazhar/cacode
cacode --version
```

The package does not compile Rust. Its `postinstall` script:

1. maps `process.platform`/`process.arch` to a Rust target triple,
2. fetches the latest GitHub release asset and its `.sha256`,
3. verifies SHA-256,
4. extracts `cacode` into the package's `vendor/` directory,
5. `bin/cacode.js` execs that binary with inherited stdio.

Requirements: Node.js ≥ 18 (for `fetch`), `tar` on Linux/macOS or PowerShell on
Windows.

Escape hatches:

```bash
CACODE_SKIP_DOWNLOAD=1 npm install -g @cecepazhar/cacode   # install wrapper only
npm rebuild @cecepazhar/cacode                             # retry the download
```

Publishing is automated by `.github/workflows/npm.yml` on GitHub release
(`NPM_TOKEN` secret required). The npm version is rewritten from the release tag.

Manual alternative without npm:

```bash
cargo install --git https://github.com/cecepazhar/cacode --locked
```
