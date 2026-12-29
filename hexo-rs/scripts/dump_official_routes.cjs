#!/usr/bin/env node
/**
 * Dumps Hexo's *logical* HTML routes in memory (before writing to the filesystem).
 *
 * Why: on case-insensitive filesystems (macOS APFS), routes like `tags/Git/index.html`
 * and `tags/git/index.html` overwrite the same physical file, and which casing wins
 * depends on Hexo's async insertion order. Reading `hexo.route` streams directly lets
 * us compare all 229 logical HTML routes exactly, without that filesystem aliasing.
 *
 * Usage:
 *   node hexo-rs/scripts/dump_official_routes.cjs /tmp/official-routes.json
 */
const fs = require('node:fs');
const path = require('node:path');
const Hexo = require('hexo');

async function streamToString(stream) {
  const chunks = [];
  for await (const chunk of stream) {
    chunks.push(Buffer.isBuffer(chunk) ? chunk : Buffer.from(String(chunk)));
  }
  return Buffer.concat(chunks).toString('utf8');
}

async function main() {
  const repoRoot = path.resolve(__dirname, '..', '..');
  const outPath = process.argv[2] || '/tmp/official-routes.json';
  const dbPath = path.join(repoRoot, 'db.json');
  const dbBackup = fs.existsSync(dbPath) ? fs.readFileSync(dbPath) : null;

  const hexo = new Hexo(repoRoot, { silent: true });
  const result = {};
  try {
    await hexo.init();
    await hexo.load();
    const htmlRoutes = hexo.route.list().filter(r => r.endsWith('.html')).sort();
    for (const route of htmlRoutes) {
      result[route] = await streamToString(hexo.route.get(route));
    }
    fs.writeFileSync(outPath, JSON.stringify(result));
    console.log(`Exported ${htmlRoutes.length} logical HTML routes to ${outPath}`);
  } finally {
    if (dbBackup !== null) {
      fs.writeFileSync(dbPath, dbBackup);
    } else if (fs.existsSync(dbPath)) {
      fs.unlinkSync(dbPath);
    }
    await hexo.exit();
  }
}

main().catch(err => {
  console.error(err);
  process.exit(1);
});
