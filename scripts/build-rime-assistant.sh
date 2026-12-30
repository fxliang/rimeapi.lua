#!/usr/bin/env sh
# Build and test the standalone assistant; no librime development headers needed.
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
manifest="$root/rust/rime-assistant/Cargo.toml"
target_dir="$root/build/rime-assistant"
cargo test --locked --manifest-path "$manifest" --target-dir "$target_dir"
cargo build --locked --release --manifest-path "$manifest" --target-dir "$target_dir"
# Replace by rename so rebuilding also works while the old TUI is running.
staged=$(mktemp "$root/.rime-assistant.XXXXXX")
trap 'rm -f "$staged"' EXIT HUP INT TERM
cp "$target_dir/release/rime-assistant" "$staged"
chmod +x "$staged"
mv -f "$staged" "$root/rime-assistant"
"$root/rime-assistant" --version
