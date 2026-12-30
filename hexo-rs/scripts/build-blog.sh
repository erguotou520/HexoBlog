#!/usr/bin/env bash
# Shared CI build script for GitHub Actions, Vercel, and local use.
# Downloads the published hexo-rs release binary and generates the site;
# no Rust or Node toolchain is required.
#
# Usage:
#   bash hexo-rs/scripts/build-blog.sh [output_dir]
# output_dir defaults to <repo_root>/public (relative paths resolve against repo root).
#
# Env:
#   HEXO_RS_VERSION  release version to download (default: 0.1.0)
#   HEXO_RS_REPO     GitHub owner/repo hosting the release (default: erguotou520/HexoBlog)

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/../.." && pwd)"

OUT_DIR="${1:-public}"
if [[ "$OUT_DIR" != /* ]]; then
  OUT_DIR="$ROOT_DIR/$OUT_DIR"
fi

HEXO_RS_VERSION="${HEXO_RS_VERSION:-0.1.0}"
HEXO_RS_REPO="${HEXO_RS_REPO:-erguotou520/HexoBlog}"

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64)  TRIPLE="x86_64-unknown-linux-gnu" ;;
  Linux-aarch64) TRIPLE="aarch64-unknown-linux-gnu" ;;
  Darwin-x86_64) TRIPLE="x86_64-apple-darwin" ;;
  Darwin-arm64)  TRIPLE="aarch64-apple-darwin" ;;
  *) echo "ERROR: unsupported platform $(uname -s)/$(uname -m)" >&2; exit 1 ;;
esac

ASSET="hexo-rs-${HEXO_RS_VERSION}-${TRIPLE}.tar.gz"
URL="https://github.com/${HEXO_RS_REPO}/releases/download/hexo-rs-v${HEXO_RS_VERSION}/${ASSET}"

# Keep the downloaded binary at a stable path so other CI steps can reuse it.
BIN_DIR="$ROOT_DIR/hexo-rs/bin"
BIN="$BIN_DIR/hexo-rs"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

echo "Downloading hexo-rs v${HEXO_RS_VERSION} (${TRIPLE})..."
curl --proto '=https' --tlsv1.2 -sSfL --retry 3 -o "$TMP_DIR/$ASSET" "$URL"
tar -xzf "$TMP_DIR/$ASSET" -C "$TMP_DIR"
mkdir -p "$BIN_DIR"
mv "$TMP_DIR/hexo-rs" "$BIN"
chmod +x "$BIN"

START=$(date +%s)
"$BIN" --root "$ROOT_DIR" --output "$OUT_DIR"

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
echo "hexo-rs build-blog.sh finished: $HTML_COUNT HTML files in $OUT_DIR (hexo-rs v${HEXO_RS_VERSION}, ${TRIPLE}, elapsed $((END - START))s)"
