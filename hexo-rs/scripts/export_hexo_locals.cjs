#!/usr/bin/env node
/**
 * Exports Hexo's rendered post `raw` / `content` / `excerpt` to a JSON snapshot so
 * `cargo run --example check_markdown -- <snapshot.json>` can verify byte-for-byte parity.
 *
 * Usage (development only, requires Node + node_modules):
 *   node hexo-rs/scripts/export_hexo_locals.cjs /tmp/hexo-locals.json
 */
const fs = require('node:fs');
const path = require('node:path');
const Hexo = require('hexo');

async function main() {
  const repoRoot = path.resolve(__dirname, '..', '..');
  const outPath = process.argv[2] || '/tmp/hexo-locals.json';
  const hexo = new Hexo(repoRoot, { silent: true });
  await hexo.init();
  await hexo.load();
  const posts = hexo.locals.get('posts').toArray().map(p => ({
    slug: p.slug,
    path: p.path,
    raw: p._content || p.raw, // Hexo stores body without front-matter in `_content`
    content: p.content,
    excerpt: p.excerpt,
  }));
  fs.writeFileSync(outPath, JSON.stringify({ posts }));
  console.log(`Wrote ${posts.length} posts to ${outPath}`);
  await hexo.exit();
}

main().catch(err => {
  console.error(err);
  process.exit(1);
});
