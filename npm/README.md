# @cecepazhar/cacode

Sovereign Rust CLI & chat agent. This npm package installs the prebuilt binary
from the GitHub release — no Rust toolchain required.

```bash
npm install -g @cecepazhar/cacode
cacode
```

- Verifies the release SHA-256 before unpacking.
- Wrapper execs the native binary with inherited stdio.
- `CACODE_SKIP_DOWNLOAD=1` installs only the wrapper; `npm rebuild @cecepazhar/cacode` retries.

Docs: <https://github.com/cecepazhar/cacode>
