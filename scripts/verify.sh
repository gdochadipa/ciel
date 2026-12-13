#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
python3 -c 'import ast, pathlib; [ast.parse(pathlib.Path(p).read_text()) for p in ("scripts/preflight.py", "scripts/backup.py", "scripts/install.py", "scripts/acceptance_diagnostics.py")]'
python3 -B -m unittest discover -s scripts -p 'test_*.py' -v
if [[ ! -f Cargo.toml || ! -f package.json ]]; then
  echo 'Required Cargo and package manifests are missing.' >&2
  exit 1
fi
cargo fmt --all -- --check
cargo clippy --offline --locked --workspace --all-targets -- -D warnings
cargo test --offline --locked --workspace
if [[ "$(uname -s)" == Linux ]]; then
  python3 -B scripts/verify_setup_profile.py
  python3 -B scripts/verify_permission_profile.py
fi
bun run build
bun run --cwd plugins/secretary-tools check:entry:bun
bun run validate
SECRETARY_HTTP_TESTS=1 bun run test
bun test scripts/acceptance.test.ts

# SDK12 host conformance has its own exact dependency lock; legacy SDK gates remain unchanged.
bun run --cwd plugins/secretary-tools check:types:sdk12
node --import ./tests/openclaw-sdk12/resolve.mjs --test tests/openclaw-sdk12/permission-host.node.mjs
