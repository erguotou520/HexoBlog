#!/usr/bin/env node
/**
 * Development-time bundler for the Markdown/highlight third-party stack.
 *
 * The generated renderer-bundle.js is committed/embedded into the Rust binary and
 * runs inside embedded QuickJS at site-generation time (no Node or Hexo runtime).
 */
import fs from 'node:fs';
import path from 'node:path';
import { createRequire, builtinModules } from 'node:module';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, '..', '..');
const require = createRequire(path.join(repoRoot, 'package.json'));
const yaml = require('js-yaml');

const siteConfig = yaml.load(fs.readFileSync(path.join(repoRoot, '_config.yml'), 'utf8'));
const pluginNames = (siteConfig.markdown?.plugins || [])
  .map(p => typeof p === 'string' ? p : p.name)
  .filter(Boolean);

const modules = [];
const idByPath = new Map();

function addModule(filePath) {
  const resolved = fs.realpathSync(filePath);
  if (idByPath.has(resolved)) return idByPath.get(resolved);
  const id = modules.length;
  idByPath.set(resolved, id);
  modules.push({ id, path: resolved, code: '' });

  let source = fs.readFileSync(resolved, 'utf8');
  if (resolved.endsWith('.json')) {
    modules[id].code = `module.exports = ${source};`;
    return id;
  }

  // Rewrite literal CommonJS require calls using AST nodes (never touch strings/comments).
  const parser = require('@babel/parser');
  const ast = parser.parse(source, { sourceType: 'unambiguous', plugins: ['dynamicImport'] });
  const replacements = [];
  const visit = node => {
    if (!node || typeof node !== 'object') return;
    if (node.type === 'CallExpression' && node.callee?.type === 'Identifier' && node.callee.name === 'require'
        && node.arguments.length >= 1 && node.arguments[0].type === 'StringLiteral') {
      const spec = node.arguments[0].value;
      const lookupSpec = spec === 'punycode' ? 'punycode/' : spec;
      if (spec.startsWith('node:') || (builtinModules.includes(lookupSpec) && lookupSpec !== 'punycode')) {
        throw new Error(`Unsupported builtin ${spec} in ${resolved}`);
      }
      let depPath;
      try {
        depPath = require.resolve(lookupSpec, { paths: [path.dirname(resolved)] });
      } catch (err) {
        throw new Error(`Cannot resolve "${spec}" from ${resolved}: ${err.message}`);
      }
      const depId = addModule(depPath);
      replacements.push([node.start, node.end, `__r(${depId})`]);
      return;
    }
    for (const [k, v] of Object.entries(node)) {
      if (k === 'loc' || k === 'leadingComments' || k === 'trailingComments' || k === 'innerComments') continue;
      if (Array.isArray(v)) v.forEach(visit);
      else if (v && typeof v.type === 'string') visit(v);
    }
  };
  visit(ast.program);
  replacements.sort((a, b) => b[0] - a[0]);
  for (const [start, end, text] of replacements) {
    source = source.slice(0, start) + text + source.slice(end);
  }
  modules[id].code = source;
  return id;
}

const markdownItId = addModule(require.resolve('markdown-it'));
const slugizeId = addModule(require.resolve('hexo-util/dist/slugize'));
const highlightUtilId = addModule(require.resolve('hexo-util/dist/highlight'));
const tokenId = addModule(require.resolve('markdown-it/lib/token'));
const rendererRequire = createRequire(require.resolve('hexo-renderer-markdown-it/lib/renderer.js'));
const pluginEntries = pluginNames.map(name => ({ name, id: addModule(rendererRequire.resolve(name)) }));

const entrySource = `
globalThis.__hexoSlugize = __r(${slugizeId});
(function () {
  const MarkdownIt = __r(${markdownItId});
  const slugize = globalThis.__hexoSlugize;
  const highlightUtil = __r(${highlightUtilId});
  const pluginModules = {
    ${pluginEntries.map(p => JSON.stringify(p.name) + ': __r(' + p.id + ')').join(',\n    ')}
  };

  const anchorPlugin = function(md, opts) {
    const Token = __r(${tokenId});
    const renderPermalink = function(slug, opts, tokens, idx) {
      const permalink = [Object.assign(new Token('link_open', 'a', 1), { attrs: [['class', opts.permalinkClass], ['href', '#' + slug]] }),
        Object.assign(new Token('text', '', 0), { content: opts.permalinkSymbol }),
        new Token('link_close', 'a', -1), Object.assign(new Token('text', '', 0), { content: '' })];
      if (opts.permalinkSide === 'right') tokens[idx + 1].children.push(...permalink);
      else tokens[idx + 1].children.unshift(...permalink);
    };
    let titleStore = {};
    const originalHeadingOpen = md.renderer.rules.heading_open;
    md.renderer.rules.heading_open = function(tokens, idx, options, env, self) {
      if (tokens[idx].tag.substr(1) >= opts.level) {
        const title = tokens[idx + 1].children.reduce((acc, t) => acc + t.content, '');
        let slug = slugize(title, { transform: opts.case, ...opts });
        if (Object.prototype.hasOwnProperty.call(titleStore, slug)) {
          titleStore[slug] = titleStore[slug] + 1;
          slug = slug + '-' + opts.collisionSuffix + titleStore[slug].toString();
        } else {
          titleStore[slug] = 1;
        }
        (!tokens[idx].attrs && (tokens[idx].attrs = []));
        tokens[idx].attrs.push(['id', slug]);
        if (opts.permalink) renderPermalink.apply(opts, [slug, opts].concat([tokens, idx, options, env, self]));
      }
      return originalHeadingOpen ? originalHeadingOpen.apply(this, arguments) : self.renderToken.apply(self, arguments);
    };
    md.core.ruler.push('clear_anchor_title_store', () => { titleStore = {}; });
  };

  function highlightFilter(code, options, hljsCfg) {
    const line_threshold = options.line_threshold || hljsCfg.line_threshold || 0;
    const shouldUseLineNumbers = typeof options.line_number === 'undefined' ? hljsCfg.line_number : options.line_number;
    const surpassesLineThreshold = options.lines_length > line_threshold;
    const gutter = shouldUseLineNumbers && surpassesLineThreshold;
    const hljsOptions = {
      autoDetect: hljsCfg.auto_detect,
      caption: options.caption,
      firstLine: options.firstLine,
      gutter,
      hljs: hljsCfg.hljs,
      lang: options.lang,
      languageAttr: typeof options.language_attr === 'undefined' ? hljsCfg.language_attr : options.language_attr,
      mark: options.mark,
      tab: hljsCfg.tab_replace,
      wrap: hljsCfg.wrap,
      stripIndent: hljsCfg.strip_indent
    };
    if (hljsCfg.first_line_number === 'inline') {
      if (typeof options.firstLineNumber !== 'undefined') hljsOptions.firstLine = options.firstLineNumber;
      else hljsOptions.gutter = false;
    }
    if (Array.isArray(hljsCfg.exclude_languages) && hljsCfg.exclude_languages.includes(hljsOptions.lang)) {
      hljsOptions.wrap = false; hljsOptions.gutter = false; hljsOptions.autoDetect = false;
    }
    return highlightUtil(code, hljsOptions);
  }

  const rBacktick = /^((?:[^\\S\\r\\n]*>){0,3}[^\\S\\r\\n]*)(\`{3,}|~{3,})[^\\S\\r\\n]*((?:.*?[^\`\\s])?)[^\\S\\r\\n]*\\n((?:[\\s\\S]*?\\n)?)(?:(?:[^\\S\\r\\n]*>){0,3}[^\\S\\r\\n]*)\\2[^\\S\\r\\n]?(\\n+|$)/gm;
  const rAllOptions = /([^\\s]+)\\s+(.+?)\\s+(https?:\\/\\/\\S+|\\/\\S+)\\s*(.+)?/;
  const rLangCaption = /([^\\s]+)\\s*(.+)?/;
  const escapeSwigTag = str => str.replace(/{/g, '&#123;').replace(/}/g, '&#125;');

  function preHighlight(markdown, hlCfg) {
    if (!markdown.includes('\`\`\`') && !markdown.includes('~~~')) return markdown;
    return markdown.replace(rBacktick, ($0, start, _fence, _args, _content, end) => {
      let content = _content.replace(/\\n$/, '');
      const args = _args.split('=').shift();
      let lang, caption;
      if (args) {
        const match = rAllOptions.exec(args) || rLangCaption.exec(args);
        if (match) {
          lang = match[1];
          if (match[2]) {
            caption = '<span>' + match[2] + '</span>';
            if (match[3]) caption += '<a href="' + match[3] + '">' + (match[4] ? match[4] : 'link') + '</a>';
          }
        }
      }
      if (start.includes('>')) {
        const depth = start.split('>').length - 1;
        const regexp = new RegExp('^([^\\\\S\\\\r\\\\n]*>){0,' + depth + '}([^\\\\S\\\\r\\\\n]|$)', 'mg');
        content = content.replace(regexp, '');
      }
      const options = { lang, caption, lines_length: content.split('\\n').length };
      const normalized = _args.replace('=+', '=');
      if (normalized.includes('=')) options.firstLineNumber = normalized.split('=')[1] || 1;
      const html = highlightFilter(content, options, hlCfg || {});
      return start + '<hexoPostRenderCodeBlock>' + escapeSwigTag(html) + '</hexoPostRenderCodeBlock>' + end;
    });
  }

  const parserCache = new Map();
  function getParser(cfg) {
    const renderOpts = Object.assign({ html: true, xhtmlOut: false, breaks: true, linkify: true, typographer: true }, cfg.markdownRender || {});
    const plugins = cfg.markdownPlugins || [];
    const anchors = cfg.anchors || null;
    const key = JSON.stringify([renderOpts, plugins, anchors]);
    if (parserCache.has(key)) return parserCache.get(key);
    let md = new MarkdownIt(cfg.preset || 'default', renderOpts);
    if (cfg.enableRules) md.enable(cfg.enableRules);
    if (cfg.disableRules) md.disable(cfg.disableRules);
    for (const p of plugins) {
      const plugin = pluginModules[p] || (typeof __r !== 'undefined' ? null : null);
      if (!plugin) throw new Error('Markdown plugin not bundled: ' + p);
      md.use(plugin);
    }
    if (anchors) md.use(anchorPlugin, Object.assign({ level: 2, collisionSuffix: 'v', permalink: false, permalinkClass: 'header-anchor' }, anchors));
    parserCache.set(key, md);
    return md;
  }

  globalThis.__hexoRender = function(payload) {
    const req = typeof payload === 'string' ? JSON.parse(payload) : payload;
    const cfg = req.config || {};
    const hlCfg = cfg.highlight || {};
    let content = preHighlight(req.markdown, hlCfg);
    const cache = [];
    content = content.replace(/<hexoPostRenderCodeBlock>([\\s\\S]+?)<\\/hexoPostRenderCodeBlock>/g, (_, inner) => '<!--code\\uFFFC' + (cache.push(inner) - 1) + '-->');
    const md = getParser(cfg);
    let html = md.render(content, { postPath: cfg.postPath || '' });
    // Hexo Tag.render escapes braces inside <code>...</code> before Nunjucks runs (code blocks
    // are still placeholders here, so only inline code is affected, matching Hexo).
    html = html.replace(/<code[^<>]*>[\\s\\S]+?<\\/code>/g, s =>
      /{% *raw *%}/.test(s) ? s : escapeSwigTag(s));
    html = html.replace(/(?:<|&lt;)!--code\\uFFFC(\\d+)--(?:>|&gt;)/g, (_, i) => cache[i]);
    return { html };
  };
})();
`;

// Include Token via markdown-it constructor state: state.Token exists in markdown-it core state.
const moduleDefs = modules.map(m => `${m.id}: function(module, exports, __r) {\n${m.code}\n}`).join(',\n');
const bundle = `(function () {\nconst __mods = {\n${moduleDefs}\n};\nconst __cache = {};\nfunction __r(id) {\n  if (__cache[id]) return __cache[id].exports;\n  const m = { exports: {} };\n  __cache[id] = m;\n  __mods[id](m, m.exports, __r);\n  return m.exports;\n}\n${entrySource}\n})();\n`;

const outFile = path.join(__dirname, '..', 'assets', 'renderer-bundle.js');
fs.writeFileSync(outFile, bundle);
console.log(`Bundled ${modules.length} modules, ${pluginNames.length} plugins -> ${outFile} (${(bundle.length / 1024).toFixed(0)} KiB)`);
