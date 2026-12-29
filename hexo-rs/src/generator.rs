use crate::filters::escape_html_hexo;
use crate::markdown::MarkdownEngine;
use crate::model::{build_tag_views, SiteModel, TagRef};
use crate::template::{render_full_page, RenderPage};
use crate::util::{escape_inferno, insight_minify, iso_millis, url_for};
use anyhow::{Context, Result};
use chrono::Datelike;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

const GENERATED_MANIFEST: &str = ".hexo-rs-generated.json";

#[derive(Debug)]
pub struct BuildStats {
    pub files_written: usize,
    pub html_files_written: usize,
    pub stale_removed: usize,
    pub logical_html_routes: usize,
}

/// Builds into an in-memory route/file map (keyed by relative file path, e.g. `index.html`),
/// without touching the filesystem.
pub fn build_virtual_files(
    model: &SiteModel, improved: bool, base_dir: &Path,
) -> Result<BTreeMap<String, Vec<u8>>> {
    let (tag_views, aliases) = build_tag_views(model, improved);
    let mut html_pages: BTreeMap<String, RenderPage> = BTreeMap::new();
    let site_url = model.site_config.get("url").and_then(Value::as_str).unwrap_or("").trim_end_matches('/').to_string();
    let pag_dir = model.pagination_dir.as_str();
    let site_tz = crate::util::site_tz(Some(&model.base_config));

    // 1. Single post pages. posts is sorted newest-first; prev = i-1, next = i+1.
    for (i, p) in model.posts.iter().enumerate() {
        html_pages.insert(p.path.clone(), RenderPage {
            layout: p.layout.clone(),
            is_post_flag: true, is_page_flag: false, is_index: false, archive: false,
            is_tags: false, is_categories: false,
            path: p.path.clone(), title: Some(p.title.clone()),
            date: Some(p.date), updated: p.updated, permalink: Some(p.permalink.clone()),
            category_name: None, tag_name: None,
            posts: vec![i], current: 1, total: 1, base: String::new(),
            year: None, month: None,
            tags_field: p.tags.clone(), content: p.content.clone(), excerpt: p.excerpt.clone(),
            cover: p.cover.clone(), og_image: p.fm.get("og_image").and_then(Value::as_str).map(str::to_owned),
            thumbnail: p.thumbnail.clone(), photos: p.photos.clone(),
            description: p.description.clone(), fm: p.fm.clone(), canonical_override: None,
        });
    }

    // 2. Source pages (about etc.); /tags/ and /categories/ are owned by Icarus's own generators.
    for sp in &model.source_pages {
        if sp.path == "tags/index.html" || sp.path == "categories/index.html" {
            continue;
        }
        if !layout_supported_for_page(&sp.layout) { continue; }
        html_pages.insert(sp.path.clone(), RenderPage {
            layout: if sp.layout.is_empty() { "page".into() } else { sp.layout.clone() },
            is_post_flag: false, is_page_flag: true, is_index: false, archive: false,
            is_tags: false, is_categories: false,
            path: sp.path.clone(), title: Some(sp.title.clone()),
            date: sp.date, updated: sp.updated, permalink: Some(sp.permalink.clone()),
            category_name: None, tag_name: None,
            posts: Vec::new(), current: 1, total: 1, base: String::new(),
            year: None, month: None,
            tags_field: sp.tags.clone(), content: sp.content.clone(), excerpt: String::new(),
            cover: sp.cover.clone(), og_image: sp.fm.get("og_image").and_then(Value::as_str).map(str::to_owned),
            thumbnail: None, photos: Vec::new(),
            description: sp.fm.get("description").and_then(Value::as_str).map(str::to_owned),
            fm: sp.fm.clone(), canonical_override: None,
        });
    }

    // 3. Icarus tags/categories aggregate pages.
    let all_tag_refs: Vec<TagRef> = if improved {
        tag_views.iter().map(|tv| TagRef { name: tv.display_name.clone(), slug: tv.slug.clone(), path: tv.path.clone() }).collect()
    } else {
        model.tags.iter().map(|t| TagRef { name: t.name.clone(), slug: t.slug.clone(), path: t.path.clone() }).collect()
    };
    let mut tags_index_rp = listing_base("tags", "tags/index.html", &all_tag_refs, true, false);
    tags_index_rp.canonical_override = Some(format!("{site_url}/tags/"));
    html_pages.insert("tags/index.html".into(), tags_index_rp);
    let mut cats_index_rp = listing_base("categories", "categories/index.html", &all_tag_refs, false, true);
    cats_index_rp.canonical_override = Some(format!("{site_url}/categories/"));
    html_pages.insert("categories/index.html".into(), cats_index_rp);

    // 4. Home pagination.
    let per_page_index = model.per_page_index;
    if per_page_index == 0 {
        let mut rp = listing_base("index", "index.html", &[], false, false);
        rp.is_index = true;
        rp.posts = (0..model.posts.len()).collect();
        rp.base = String::new();
        rp.canonical_override = Some(format!("{site_url}/"));
        html_pages.insert("index.html".into(), rp);
    } else {
        let total = ceil_pages(model.posts.len(), per_page_index).max(1);
        for current in 1..=total {
            let start = per_page_index * (current - 1);
            let end = (start + per_page_index).min(model.posts.len());
            let route = if current == 1 { "index.html".to_string() } else { format!("{pag_dir}/{current}/index.html") };
            let mut rp = listing_base("index", &route, &[], false, false);
            rp.is_index = true;
            rp.posts = (start..end).collect();
            rp.current = current; rp.total = total;
            rp.base = String::new();
            let pretty = if current == 1 { "/".to_string() } else { format!("/{pag_dir}/{current}/") };
            rp.canonical_override = Some(format!("{site_url}{pretty}"));
            html_pages.insert(route, rp);
        }
    }

    // 5. Archive pagination (all, yearly, monthly).
    let archive_root = format!("{}/", model.archive_dir.trim_end_matches('/'));
    gen_archive_pagination(model, &mut html_pages, &archive_root, (0..model.posts.len()).collect(), None, None, improved, &site_url);

    let mut by_year: BTreeMap<i32, Vec<usize>> = BTreeMap::new();
    for (i, p) in model.posts.iter().enumerate() {
        let y = p.date.with_timezone(&site_tz).year();
        by_year.entry(y).or_default().push(i);
    }
    if model.site_config.get("archive_generator").and_then(|a| a.get("yearly")).and_then(Value::as_bool).unwrap_or(true) {
        for (&year, year_indices) in &by_year {
            let year_base = format!("{archive_root}{year}/");
            gen_archive_pagination(model, &mut html_pages, &year_base, year_indices.clone(), Some(year), None, improved, &site_url);
            if model.site_config.get("archive_generator").and_then(|a| a.get("monthly")).and_then(Value::as_bool).unwrap_or(true) {
                let mut months: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
                for &idx in year_indices {
                    let m = model.posts[idx].date.with_timezone(&site_tz).month();
                    months.entry(m).or_default().push(idx);
                }
                for (&month, month_indices) in &months {
                    let month_base = format!("{year_base}{month:02}/");
                    gen_archive_pagination(model, &mut html_pages, &month_base, month_indices.clone(), Some(year), Some(month), improved, &site_url);
                }
            }
        }
    }

    // 6. Tag pagination from tag_views.
    let per_page_tag = model.per_page_tag;
    for tv in &tag_views {
        if tv.posts.is_empty() { continue; }
        let base = format!("{}/", tv.path.trim_end_matches('/'));
        let total = if per_page_tag == 0 { 1 } else { ceil_pages(tv.posts.len(), per_page_tag).max(1) };
        for current in 1..=total {
            let posts_slice = if per_page_tag == 0 { tv.posts.clone() } else {
                let start = per_page_tag * (current - 1);
                let end = (start + per_page_tag).min(tv.posts.len());
                tv.posts[start..end].to_vec()
            };
            let route = if current == 1 {
                format!("{base}index.html")
            } else {
                format!("{base}{pag_dir}/{current}/index.html")
            };
            let mut rp = listing_base("tag", &route, &[], false, false);
            rp.tag_name = Some(tv.display_name.clone());
            rp.posts = posts_slice;
            rp.current = current; rp.total = total; rp.base = base.clone();
            let pretty_rel = if current == 1 { base.clone() } else { format!("{base}{pag_dir}/{current}/") };
            rp.canonical_override = Some(format!("{site_url}{}", url_for(&pretty_rel, &model.base_config)));
            html_pages.insert(route, rp);
        }
    }

    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let link_fixer = if improved { Some(crate::improve::LinkFixer::new(model, base_dir)) } else { None };
    for (route, page) in &html_pages {
        let mut html = render_full_page(model, page, &tag_views, improved);
        if let Some(fixer) = &link_fixer {
            html = fixer.apply(&html);
        }
        files.insert(route.clone(), html.into_bytes());
    }

    // 7. JSON generators: manifest.json and content.json (Icarus insight generator).
    let manifest = json!({
        "name": model.site_config.get("title").cloned().unwrap_or(Value::String(String::new())),
        "start_url": url_for("/index.html", &model.base_config)
    });
    // Preserve manifest field order via Map.
    let mut m_map = Map::new();
    m_map.insert("name".into(), manifest["name"].clone());
    m_map.insert("start_url".into(), manifest["start_url"].clone());
    files.insert("manifest.json".into(), serde_json::to_vec(&Value::Object(m_map))?);

    files.insert("content.json".into(), build_content_json(model, &tag_views)?);

    // 8. Embedded theme and component assets.
    for (rel, bytes) in embedded_assets() {
        files.insert(rel.to_string(), bytes.to_vec());
    }

    // 9. Static files from source/ (non-Markdown, non-hidden/underscore paths).
    copy_source_statics(model, base_dir, &mut files);

    // 10. Improved extras: feeds, sitemap, tag alias redirects on case-sensitive filesystems.
    if improved {
        files.insert("atom.xml".into(), build_atom_feed(model).into_bytes());
        files.insert("sitemap.xml".into(), build_sitemap(model, &html_pages, &tag_views).into_bytes());
        // Alias redirects are added during disk write if the target filesystem is case-sensitive.
        drop(aliases);
    }

    Ok(files)
}

pub fn compute_aliases(model: &SiteModel) -> Vec<(String, String)> {
    build_tag_views(model, true).1
}

fn layout_supported_for_page(layout: &str) -> bool {
    matches!(layout, "page" | "post" | "index" | "tags" | "categories" | "archive" | "tag")
}

fn ceil_pages(len: usize, per_page: usize) -> usize {
    if per_page == 0 { 1 } else { (len + per_page - 1) / per_page }
}

#[allow(clippy::too_many_arguments)]
fn listing_base(layout: &str, path: &str, tags: &[TagRef], is_tags: bool, is_categories: bool) -> RenderPage {
    RenderPage {
        layout: layout.to_string(), is_post_flag: false, is_page_flag: false,
        is_index: layout == "index", archive: layout == "archive",
        is_tags, is_categories, path: path.to_string(), title: None, date: None, updated: None,
        permalink: None, category_name: None, tag_name: None, posts: Vec::new(),
        current: 1, total: 1, base: String::new(), year: None, month: None,
        tags_field: tags.to_vec(), content: String::new(), excerpt: String::new(),
        cover: None, og_image: None, thumbnail: None, photos: Vec::new(), description: None,
        fm: Map::new(), canonical_override: None,
    }
}

#[allow(clippy::too_many_arguments)]
fn gen_archive_pagination(
    model: &SiteModel, out: &mut BTreeMap<String, RenderPage>, base: &str,
    indices: Vec<usize>, year: Option<i32>, month: Option<u32>,
    _improved: bool, site_url: &str,
) {
    if indices.is_empty() { return; }
    let per_page = model.per_page_archive;
    let total = if per_page == 0 { 1 } else { ceil_pages(indices.len(), per_page).max(1) };
    for current in 1..=total {
        let slice = if per_page == 0 { indices.clone() } else {
            let s = per_page * (current - 1);
            let e = (s + per_page).min(indices.len());
            indices[s..e].to_vec()
        };
        let route = if current == 1 {
            format!("{base}index.html")
        } else {
            format!("{base}{}/{current}/index.html", model.pagination_dir)
        };
        let mut rp = listing_base("archive", &route, &[], false, false);
        rp.posts = slice; rp.current = current; rp.total = total; rp.base = base.to_string();
        rp.year = year; rp.month = month;
        let pretty = if current == 1 { format!("/{base}") } else { format!("/{base}{}/{current}/", model.pagination_dir) };
        rp.canonical_override = Some(format!("{site_url}{}", url_for(&pretty, &model.base_config)));
        out.insert(route, rp);
    }
}

fn build_content_json(model: &SiteModel, tag_views: &[crate::model::TagView]) -> Result<Vec<u8>> {
    let escape = |s: &str| escape_html_hexo(s).trim().to_string();
    let mut posts_arr = Vec::new();
    for p in &model.posts {
        posts_arr.push(json!({
            "title": escape(&p.title),
            "text": insight_minify(&p.content),
            "link": url_for(&p.path, &model.base_config)
        }));
    }
    let tags_arr: Vec<Value> = tag_views.iter().map(|t| json!({
        "name": escape(&t.display_name),
        "slug": insight_minify(&t.slug),
        "link": url_for(&t.path, &model.base_config)
    })).collect();
    let cats: Vec<Value> = model.categories.iter().map(|t| json!({
        "name": escape(&t.name),
        "slug": insight_minify(&t.slug),
        "link": url_for(&t.path, &model.base_config)
    })).collect();
    let pages_arr: Vec<Value> = model.source_pages.iter().map(|sp| json!({
        "title": escape(&sp.title),
        "text": insight_minify(&sp.content),
        "link": url_for(&sp.path, &model.base_config)
    })).collect();
    let root = json!({ "posts": posts_arr, "tags": tags_arr, "categories": cats, "pages": pages_arr });
    Ok(serde_json::to_vec(&root)?)
}

fn embedded_assets() -> Vec<(&'static str, &'static [u8])> {
    vec![
        ("css/default.css", include_bytes!("../assets/theme/css/default.css")),
        ("css/cyberpunk.css", include_bytes!("../assets/theme/css/cyberpunk.css")),
        ("css/style.css", include_bytes!("../assets/theme/css/style.css")),
        ("js/main.js", include_bytes!("../assets/theme/js/main.js")),
        ("js/column.js", include_bytes!("../assets/theme/js/column.js")),
        ("js/animation.js", include_bytes!("../assets/theme/js/animation.js")),
        ("js/back_to_top.js", include_bytes!("../assets/theme/js/back_to_top.js")),
        ("js/pjax.js", include_bytes!("../assets/theme/js/pjax.js")),
        ("js/algolia.js", include_bytes!("../assets/component-js/algolia.js")),
        ("js/google_cse.js", include_bytes!("../assets/component-js/google_cse.js")),
        ("js/insight.js", include_bytes!("../assets/component-js/insight.js")),
        ("js/toc.js", include_bytes!("../assets/component-js/toc.js")),
        ("img/avatar.png", include_bytes!("../assets/theme/img/avatar.png")),
        ("img/favicon.svg", include_bytes!("../assets/theme/img/favicon.svg")),
        ("img/logo.svg", include_bytes!("../assets/theme/img/logo.svg")),
        ("img/og_image.png", include_bytes!("../assets/theme/img/og_image.png")),
        ("img/razor-bottom-black.svg", include_bytes!("../assets/theme/img/razor-bottom-black.svg")),
        ("img/razor-top-black.svg", include_bytes!("../assets/theme/img/razor-top-black.svg")),
    ]
}

fn copy_source_statics(_model: &SiteModel, base_dir: &Path, files: &mut BTreeMap<String, Vec<u8>>) {
    let source_dir = base_dir.join("source");
    for entry in WalkDir::new(&source_dir).sort_by_file_name() {
        let Ok(entry) = entry else { continue };
        if !entry.file_type().is_file() { continue; }
        let rel = entry.path().strip_prefix(&source_dir).unwrap();
        let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        if parts.iter().any(|p| p.starts_with('_') || p.starts_with('.')) { continue; }
        if rel.extension().and_then(|s| s.to_str()) == Some("md") { continue; }
        if let Ok(bytes) = fs::read(entry.path()) {
            files.insert(rel.to_string_lossy().replace('\\', "/"), bytes);
        }
    }
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn build_atom_feed(model: &SiteModel) -> String {
    let site_url = model.site_config.get("url").and_then(Value::as_str).unwrap_or("");
    let title = model.site_config.get("title").and_then(Value::as_str).unwrap_or("");
    let author = model.site_config.get("author").and_then(Value::as_str).unwrap_or("");
    let updated = model.posts.first().map(|p| iso_millis(p.date)).unwrap_or_else(|| "1970-01-01T00:00:00.000Z".into());
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<feed xmlns=\"http://www.w3.org/2005/Atom\" xml:lang=\"zh-CN\">\n  <title>{}</title>\n  <link href=\"{}\" rel=\"alternate\"/>\n  <link href=\"{}/atom.xml\" rel=\"self\"/>\n  <id>{}/</id>\n  <updated>{updated}</updated>\n  <author><name>{}</name></author>\n",
        xml_escape(title), xml_escape(site_url), xml_escape(site_url), xml_escape(site_url), xml_escape(author)
    );
    for p in model.posts.iter().take(30) {
        out.push_str(&format!(
            "  <entry>\n    <title>{}</title>\n    <link href=\"{}\" rel=\"alternate\"/>\n    <id>{}</id>\n    <published>{}</published>\n    <updated>{}</updated>\n    <author><name>{}</name></author>\n    <content type=\"html\">{}</content>\n  </entry>\n",
            xml_escape(&p.title), xml_escape(&p.permalink), xml_escape(&p.permalink),
            iso_millis(p.date), iso_millis(p.updated.unwrap_or(p.date)), xml_escape(author),
            xml_escape(if p.excerpt.is_empty() { &p.content } else { &p.excerpt })
        ));
    }
    out.push_str("</feed>\n");
    out
}

fn build_sitemap(model: &SiteModel, html_pages: &BTreeMap<String, RenderPage>, _tag_views: &[crate::model::TagView]) -> String {
    let site_url = model.site_config.get("url").and_then(Value::as_str).unwrap_or("").trim_end_matches('/');
    let mut urls = BTreeSet::new();
    for (route, page) in html_pages {
        // Skip pages carrying robots noindex; /tags/ and /categories/ are indexable and included via canonical_override.
        if page.archive || page.is_tag() || page.is_category() {
            continue;
        }
        if let Some(u) = page.canonical_override.clone().or_else(|| page.permalink.clone()) {
            urls.insert(u);
        } else {
            urls.insert(format!("{site_url}{}", url_for(&format!("/{route}"), &model.base_config)));
        }
    }
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n");
    for u in urls {
        out.push_str(&format!("  <url><loc>{}</loc></url>\n", xml_escape(&u)));
    }
    out.push_str("</urlset>\n");
    out
}

fn redirect_html(target_href: &str) -> String {
    format!(
        "<!doctype html>\n<html lang=\"zh-CN\"><head><meta charset=\"utf-8\"><link rel=\"canonical\" href=\"{0}\"><meta http-equiv=\"refresh\" content=\"0; url={0}\"><title>Redirect</title></head><body><p><a href=\"{0}\">跳转到合并后的标签页</a></p><script>location.replace({1});</script></body></html>",
        escape_inferno(target_href),
        serde_json::to_string(target_href).unwrap()
    )
}

fn fs_is_case_sensitive(dir: &Path) -> bool {
    let probe_a = dir.join(".hexo_rs_case_probe_a");
    let probe_b = dir.join(".hexo_rs_case_probe_A");
    if fs::write(&probe_a, b"x").is_err() { return true; }
    let case_sensitive = !probe_b.exists();
    let _ = fs::remove_file(&probe_a);
    if probe_b.exists() { let _ = fs::remove_file(&probe_b); }
    case_sensitive
}

fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_name = format!(".{}.tmp-{}", path.file_name().unwrap_or_default().to_string_lossy(), std::process::id());
    let tmp = path.with_file_name(tmp_name);
    fs::write(&tmp, data)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

/// Inserts redirect stub pages for non-canonical tag casings on case-sensitive filesystems
/// (e.g. Linux CI/deploy targets). On case-insensitive filesystems these files would overwrite
/// the canonical merged tag pages, so `write_to_disk` only calls this after probing.
pub fn add_alias_redirects(files: &mut BTreeMap<String, Vec<u8>>, model: &SiteModel) -> usize {
    let site_url = model.site_config.get("url").and_then(Value::as_str).unwrap_or("").trim_end_matches('/');
    let mut added = 0usize;
    for (alias_route, canonical_rel) in compute_aliases(model) {
        let target = format!("{site_url}{}", url_for(&canonical_rel, &model.base_config));
        files.insert(alias_route, redirect_html(&target).into_bytes());
        added += 1;
    }
    added
}

/// Writes virtual files to `out_dir` and removes only stale files listed in our previous manifest.
pub fn write_to_disk(virtual_files: BTreeMap<String, Vec<u8>>, out_dir: &Path, improved: bool, model: &SiteModel) -> Result<BuildStats> {
    fs::create_dir_all(out_dir)?;
    let mut files = virtual_files;
    let logical_html_routes = files.keys().filter(|k| k.ends_with(".html")).count();
    if improved && fs_is_case_sensitive(out_dir) {
        add_alias_redirects(&mut files, model);
    }

    let manifest_path = out_dir.join(GENERATED_MANIFEST);
    let old_paths: Vec<String> = fs::read_to_string(&manifest_path).ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v["files"].as_array().cloned())
        .map(|arr| arr.into_iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
        .unwrap_or_default();

    let current_set: BTreeSet<String> = files.keys().cloned().collect();
    let mut stale_removed = 0usize;
    for old in old_paths {
        if current_set.contains(&old) { continue; }
        // Refuse paths that escape the output directory.
        let rel = Path::new(&old);
        if rel.components().any(|c| matches!(c, std::path::Component::ParentDir)) { continue; }
        let target = out_dir.join(rel);
        if target.is_file() {
            fs::remove_file(&target)?;
            stale_removed += 1;
            // Prune empty parent directories up to out_dir.
            let mut parent = target.parent().map(Path::to_path_buf);
            while let Some(p) = parent {
                if p == out_dir { break; }
                if fs::read_dir(&p).map(|mut it| it.next().is_none()).unwrap_or(false) {
                    let _ = fs::remove_dir(&p);
                    parent = p.parent().map(Path::to_path_buf);
                } else {
                    break;
                }
            }
        }
    }

    let mut written = 0usize;
    let mut html_written = 0usize;
    for (rel, data) in &files {
        write_atomic(&out_dir.join(rel), data)?;
        written += 1;
        if rel.ends_with(".html") { html_written += 1; }
    }
    let manifest = json!({ "files": files.keys().collect::<Vec<_>>() });
    write_atomic(&manifest_path, &serde_json::to_vec_pretty(&manifest)?)?;

    Ok(BuildStats {
        files_written: written, html_files_written: html_written,
        stale_removed, logical_html_routes,
    })
}

/// `hexo clean` equivalent restricted to files previously written by hexo-rs.
pub fn clean_manifest_files(out_dir: &Path) -> Result<usize> {
    let manifest_path = out_dir.join(GENERATED_MANIFEST);
    let Ok(text) = fs::read_to_string(&manifest_path) else { return Ok(0) };
    let value: Value = serde_json::from_str(&text)?;
    let mut removed = 0usize;
    if let Some(arr) = value["files"].as_array() {
        for item in arr {
            if let Some(rel_str) = item.as_str() {
                let rel = Path::new(rel_str);
                if rel.components().any(|c| matches!(c, std::path::Component::ParentDir)) { continue; }
                let p = out_dir.join(rel);
                if p.is_file() { fs::remove_file(&p)?; removed += 1; }
            }
        }
    }
    if manifest_path.exists() { fs::remove_file(&manifest_path)?; }
    Ok(removed)
}

pub fn default_output_dir(base_dir: &Path, site_config: &Value) -> PathBuf {
    let public_dir = site_config.get("public_dir").and_then(Value::as_str).unwrap_or("public");
    let p = Path::new(public_dir);
    if p.is_absolute() { p.to_path_buf() } else { base_dir.join(p) }
}

/// Loads the model and builds in one convenience call.
pub fn generate_to_dir(base_dir: &Path, out_dir: &Path, improved: bool) -> Result<BuildStats> {
    let engine = MarkdownEngine::new()?;
    let model = SiteModel::load(base_dir, &engine)?;
    let files = build_virtual_files(&model, improved, base_dir)?;
    write_to_disk(files, out_dir, improved, &model)
        .with_context(|| format!("write generated site to {}", out_dir.display()))
}
