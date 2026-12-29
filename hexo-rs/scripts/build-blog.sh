#!/usr/bin/env bash
# Shared CI build script for GitHub Actions and Netlify.
# Builds the Rust binary and generates the improved-mode site; Node is NOT required.
#
# Usage:
#   bash hexo-rs/scripts/build-blog.sh [output_dir]
# output_dir defaults to <repo_root>/public (relative paths resolve against repo root).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/../.." && pwd)"

OUT_DIR="${1:-public}"
if [[ "$OUT_DIR" != /* ]]; then
  OUT_DIR="$ROOT_DIR/$OUT_DIR"
fi

export PATH="$HOME/.cargo/bin:/usr/local/cargo/bin:$PATH"

if ! command -v cargo >/dev/null 2>&1; then
  echo "cargo not found; installing minimal stable Rust toolchain via rustup..."
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable
  # shellcheck disable=SC1091
  source "$HOME/.cargo/env"
fi

START=$(date +%s)
cargo build --release --manifest-path "$ROOT_DIR/hexo-rs/Cargo.toml"
"$ROOT_DIR/hexo-rs/target/release/hexo-rs" --root "$ROOT_DIR" --output "$OUT_DIR"

# Internal incremental-state file is not part of the website; never publish it.
rm -f "$OUT_DIR/.hexo-rs-generated.json"

for required in index.html about/index.html tags/index.html atom.xml sitemap.xml content.json manifest.json; do
  if [[ ! -f "$OUT_DIR/$required" ]]; then
    echo "ERROR: expected generated file missing: $OUT_DIR/$required" >&2
    exit 1
  fi
done

HTML_COUNT=$(find "$OUT_DIR" -name '*.html' | wc -l | tr -d ' ')
END=$(date +%s)
echo "hexo-rs build-blog.sh finished: $HTML_COUNT HTML files in $OUT_DIR (elapsed $((END - START))s)"
