#!/usr/bin/env python3
"""Compare generated site output against an official Hexo build.

Usage:
  python3 hexo-rs/scripts/compare_site.py <official_dir> <generated_dir> [--compat]
  python3 hexo-rs/scripts/compare_site.py <official_routes.json> <generated_routes.json> [--compat]
    (compare in-memory logical HTML route maps exported by dump_official_routes.cjs and
     examples/dump_virtual_routes.rs, unaffected by case-insensitive disk collisions)
"""
import json
import os
import re
import sys
from html.parser import HTMLParser

VOID_TAGS = {
    'area', 'base', 'br', 'col', 'embed', 'hr', 'img', 'input', 'link', 'meta',
    'param', 'source', 'track', 'wbr',
}


class Node:
    __slots__ = ('tag', 'attrs', 'children', 'parent')
    def __init__(self, tag, attrs, parent=None):
        self.tag = tag
        self.attrs = dict(attrs)
        self.children = []
        self.parent = parent


class DOMBuilder(HTMLParser):
    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.root = Node('#root', {})
        self.stack = [self.root]

    def handle_starttag(self, tag, attrs):
        node = Node(tag, [(k, v if v is not None else '') for k, v in attrs], self.stack[-1])
        self.stack[-1].children.append(node)
        if tag not in VOID_TAGS:
            self.stack.append(node)

    def handle_startendtag(self, tag, attrs):
        self.handle_starttag(tag, attrs)
        if tag not in VOID_TAGS and len(self.stack) > 1 and self.stack[-1].tag == tag:
            self.stack.pop()

    def handle_endtag(self, tag):
        for i in range(len(self.stack) - 1, 0, -1):
            if self.stack[i].tag == tag:
                del self.stack[i:]
                break

    def handle_data(self, data):
        if not data:
            return
        parent = self.stack[-1]
        if parent.children and isinstance(parent.children[-1], str):
            parent.children[-1] += data
        else:
            parent.children.append(data)

    # Comments deliberately ignored (Inferno renders <!--!--> placeholders for empty fragments).


def sort_article_tag_metas(node):
    # Article tag links: Hexo orders post.tags by global tag DB insertion order (non-deterministic
    # across clean builds); hexo-rs uses deterministic front-matter order. Sort link children here.
    if node.tag == 'div' and 'article-tags' in node.attrs.get('class', '').split():
        fixed = []
        links = []
        for c in node.children:
            if isinstance(c, Node) and c.tag == 'a':
                links.append(c)
            else:
                fixed.append(c)
        links.sort(key=lambda n: ''.join(flatten_text(n)))
        node.children = fixed[:1] + links if fixed and isinstance(fixed[0], Node) and fixed[0].tag == 'span' else fixed + links
        return
    children = [c for c in node.children]
    i = 0
    while i < len(children):
        c = children[i]
        if isinstance(c, Node) and c.tag == 'meta' and c.attrs.get('property') == 'article:tag':
            j = i
            group = []
            while j < len(children) and isinstance(children[j], Node) and children[j].attrs.get('property') == 'article:tag':
                group.append(children[j])
                j += 1
            group.sort(key=lambda n: n.attrs.get('content', ''))
            children[i:j] = group
            i = j
        else:
            i += 1
    node.children = children
    for c in node.children:
        if isinstance(c, Node):
            sort_article_tag_metas(c)


def remove_about_date_nodes(node):
    """Drop build-time drifted fields on source pages without explicit front-matter date."""
    def is_article_pub(n):
        return isinstance(n, Node) and n.tag == 'meta' and n.attrs.get('property') in ('article:published_time', 'article:modified_time')

    new_children = []
    for c in node.children:
        if isinstance(c, Node) and is_article_pub(c):
            continue
        if isinstance(c, Node):
            remove_about_date_nodes(c)
            # In JSON-LD script for about, drop datePublished/dateModified keys
            if c.tag == 'script' and c.attrs.get('type') == 'application/ld+json' and c.children:
                try:
                    data = json.loads(c.children[0])
                    data.pop('datePublished', None)
                    data.pop('dateModified', None)
                    c.children[0] = json.dumps(data, ensure_ascii=False, separators=(',', ':'))
                except Exception:
                    pass
            # Drop licensing 发布于 block (div.level-item.is-narrow containing h6 '发布于')
            if c.tag == 'div' and 'level-item' in c.attrs.get('class', '').split():
                txt = ''.join(x for x in flatten_text(c))
                if txt.startswith('发布于'):
                    continue
        new_children.append(c)
    node.children = new_children


def flatten_text(node):
    for c in node.children:
        if isinstance(c, str):
            yield c
        else:
            yield from flatten_text(c)


def diff_nodes(a, b, path='/'):
    if isinstance(a, str) or isinstance(b, str):
        if a != b:
            return f"{path}: text differs:\n  A: {a!r}\n  B: {b!r}"
        return None
    if a.tag != b.tag:
        return f"{path}: tag differs: A={a.tag} B={b.tag}"
    if a.attrs != b.attrs:
        # Find differing keys
        diffs = []
        for k in sorted(set(a.attrs) | set(b.attrs)):
            if a.attrs.get(k) != b.attrs.get(k):
                diffs.append(f"{k}: A={a.attrs.get(k)!r} B={b.attrs.get(k)!r}")
        return f"{path}/{a.tag}: attrs differ: " + '; '.join(diffs)
    if len(a.children) != len(b.children):
        return (f"{path}/{a.tag}: child count differs A={len(a.children)} B={len(b.children)}\n"
                f"  A tail: {serialize_brief(a)[-400:]}\n  B tail: {serialize_brief(b)[-400:]}")
    for idx, (ca, cb) in enumerate(zip(a.children, b.children)):
        tag = ca.tag if isinstance(ca, Node) else 'text'
        d = diff_nodes(ca, cb, f"{path}/{tag}[{idx}]")
        if d:
            return d
    return None


def serialize_brief(node):
    if isinstance(node, str):
        return node
    attrs = ''.join(f' {k}="{v}"' for k, v in node.attrs.items())
    inner = ''.join(serialize_brief(c) for c in node.children)
    if node.tag in VOID_TAGS:
        return f'<{node.tag}{attrs}>'
    return f'<{node.tag}{attrs}>{inner}</{node.tag}>'


def main():
    official = sys.argv[1]
    generated = sys.argv[2]
    compat = '--compat' in sys.argv

    def rel_files(root, pred):
        out = set()
        for r, _, fs in os.walk(root):
            for f in fs:
                rel = os.path.relpath(os.path.join(r, f), root)
                if pred(rel):
                    out.add(rel)
        return out

    if official.endswith('.json') and generated.endswith('.json'):
        off_map = json.load(open(official, encoding='utf-8'))
        gen_map = json.load(open(generated, encoding='utf-8'))
        report_html_maps(off_map, gen_map)
        return

    def read_map(root):
        out = {}
        for rel in rel_files(root, lambda p: p.endswith('.html')):
            out[rel] = open(os.path.join(root, rel), 'rb').read().decode('utf-8')
        return out
    report_html_maps(read_map(official), read_map(generated))

    # Non-HTML comparison
    off_assets = rel_files(official, lambda p: not p.endswith('.html'))
    gen_assets = rel_files(generated, lambda p: not p.endswith('.html') and p != '.hexo-rs-generated.json')
    missing_a = sorted(off_assets - gen_assets)
    extra_a = sorted(gen_assets - off_assets)
    same_a, diff_a = 0, []
    for rel in sorted(off_assets & gen_assets):
        ba = open(os.path.join(official, rel), 'rb').read()
        bb = open(os.path.join(generated, rel), 'rb').read()
        if rel == 'content.json':
            ja, jb = json.loads(ba), json.loads(bb)
            ok = True
            for key in ('posts', 'tags', 'categories', 'pages'):
                ka = sorted(ja.get(key, []), key=lambda x: x.get('link', x.get('slug', '')))
                kb = sorted(jb.get(key, []), key=lambda x: x.get('link', x.get('slug', '')))
                if ka != kb:
                    ok = False
                    for item_a, item_b in zip(ka, kb):
                        if item_a != item_b:
                            diff_a.append(f"content.json {key} item {item_a.get('link')} differs:\n    A={str(item_a)[:220]}\n    B={str(item_b)[:220]}")
                            break
                    break
            if ok:
                same_a += 1
        elif ba == bb:
            same_a += 1
        else:
            diff_a.append(f"{rel} bytes differ ({len(ba)} vs {len(bb)})")
    print(f"\nNon-HTML assets: official={len(off_assets)} generated(excl. internal manifest)={len(gen_assets)}")
    print(f"Missing assets: {len(missing_a)} {missing_a[:10]}")
    print(f"Extra assets: {len(extra_a)} {extra_a[:10]}")
    print(f"Matching assets: {same_a}/{len(off_assets & gen_assets)}")
    for d in diff_a[:10]:
        print('  ASSET DIFF:', d)


def report_html_maps(off_map, gen_map):
    off_html, gen_html = set(off_map), set(gen_map)
    missing = sorted(off_html - gen_html)
    extra = sorted(gen_html - off_html)
    print(f"HTML files/routes: official={len(off_html)} generated={len(gen_html)} missing={len(missing)} extra={len(extra)}")
    if missing:
        print('  missing sample:', missing[:10])
    if extra:
        print('  extra sample:', extra[:10])

    dom_equal = 0
    byte_equal = 0
    diffs = []
    for rel in sorted(off_html & gen_html):
        a_raw, b_raw = off_map[rel], gen_map[rel]
        if a_raw.replace('<!--!-->', '') == b_raw.replace('<!--!-->', ''):
            byte_equal += 1
        pa = DOMBuilder(); pa.feed(a_raw); pa.close()
        pb = DOMBuilder(); pb.feed(b_raw); pb.close()
        sort_article_tag_metas(pa.root)
        sort_article_tag_metas(pb.root)
        if rel == 'about/index.html':
            remove_about_date_nodes(pa.root)
            remove_about_date_nodes(pb.root)
        d = diff_nodes(pa.root, pb.root)
        if d is None:
            dom_equal += 1
        else:
            diffs.append((rel, d))

    print(f"DOM-equivalent HTML (ignoring comments): {dom_equal}/{len(off_html & gen_html)}")
    print(f"Byte-identical HTML: {byte_equal}/{len(off_html & gen_html)}")
    for rel, d in diffs[:25]:
        print(f"\nDIFF {rel}:\n  {d}")
    print(f"\nTotal pages with DOM diffs: {len(diffs)}")

if __name__ == '__main__':
    main()
