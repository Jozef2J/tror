#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
command -v deslop-please
rust-analyzer --version
test -f "$(rustc --print sysroot)/lib/rustlib/src/rust/library/core/src/lib.rs" || {
    echo 'Install rust-src for the active toolchain' >&2
    exit 1
}
git diff --check
git diff --cached --check
cargo metadata --locked --format-version 1 >/dev/null
cargo audit
cargo build --locked
cargo test --locked
cargo test --locked ui_ -- --ignored --test-threads=1
cargo test --locked --manifest-path sdk/Cargo.toml
cargo clippy --locked --all-targets
RAYON_NUM_THREADS=2 deslop-please --allow .deslop-please.allow
