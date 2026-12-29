use crate::filters::{apply_external_links, extract_excerpt};
use crate::frontmatter::{normalize_str_list, parse, parse_date_value_in_tz};
use crate::markdown::MarkdownEngine;
use crate::util::url_for;
use anyhow::{anyhow, Context as _, Result};
use chrono::{DateTime, Datelike, Utc};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

#[derive(Debug, Clone)]
pub struct TagRef {
    pub name: String,
    pub slug: String,
    pub path: String,
}

#[derive(Debug, Clone)]
pub struct Tag {
    pub name: String,
    pub slug: String,
    pub path: String,
    /// Indices into `SiteModel.posts` (which is sorted newest-first).
    pub posts: Vec<usize>,
}

#[derive(Debug, Clone)]
pub struct Post {
    pub fm: Map<String, Value>,
    pub title: String,
    pub slug: String,
    pub path: String,
    pub permalink: String,
    pub date: DateTime<Utc>,
    pub updated: Option<DateTime<Utc>>,
    pub raw: String,
    pub content: String,
    pub excerpt: String,
    pub tags: Vec<TagRef>,
    pub categories: Vec<TagRef>,
    pub cover: Option<String>,
    pub thumbnail: Option<String>,
    pub link: Option<String>,
    pub author: Option<String>,
    pub description: Option<String>,
    pub photos: Vec<String>,
    pub layout: String,
}

#[derive(Debug, Clone)]
pub struct SourcePage {
    pub fm: Map<String, Value>,
    pub title: String,
    pub layout: String,
    pub path: String,
    pub permalink: String,
    pub raw: String,
    pub content: String,
    pub date: Option<DateTime<Utc>>,
    pub updated: Option<DateTime<Utc>>,
    pub tags: Vec<TagRef>,
    pub cover: Option<String>,
}

pub struct SiteModel {
    pub base_dir: PathBuf,
    pub theme_dir: PathBuf,
    pub site_config: Value,
    pub theme_config: Value,
    pub base_config: Value, // shallow merge of site_config + theme_config
    /// Sorted newest-first (by `-date`), matching Hexo's index/archive/post sort order.
    pub posts: Vec<Post>,
    pub source_pages: Vec<SourcePage>,
    pub tags: Vec<Tag>, // sorted by name (code point), matches widget sorting
    pub categories: Vec<Tag>,
    pub per_page_index: usize,
    pub per_page_archive: usize,
    pub per_page_tag: usize,
    pub pagination_dir: String,
    pub archive_dir: String,
    pub tag_dir: String,
    pub category_dir: String,
}

fn load_yaml(path: &Path) -> Result<Value> {
    let text = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let v: Value = serde_yaml::from_str(&text).with_context(|| format!("parse YAML {}", path.display()))?;
    Ok(v)
}

pub fn shallow_merge(base: &mut Value, overlay: &Value) {
    if let (Some(dst), Some(src)) = (base.as_object_mut(), overlay.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
}

fn merge_defaults(target: &mut Value, defaults: &Value) {
    let map = target.as_object_mut().unwrap();
    for (k, v) in defaults.as_object().unwrap() {
        if !map.contains_key(k) {
            map.insert(k.clone(), v.clone());
        }
    }
}

impl SiteModel {
    pub fn load(base_dir: impl Into<PathBuf>, engine: &MarkdownEngine) -> Result<Self> {
        let base_dir = base_dir.into();
        let mut site_config = load_yaml(&base_dir.join("_config.yml"))?;
        merge_defaults(&mut site_config, &json!({
            "root": "/", "permalink": ":year/:month/:day/:title/", "default_layout": "post",
            "pagination_dir": "page", "tag_dir": "tags", "archive_dir": "archives",
            "category_dir": "categories", "date_format": "YYYY-MM-DD", "time_format": "HH:mm:ss",
            "updated_option": "mtime", "relative_link": false,
            "index_generator": {"per_page": 10, "order_by": "-date"},
            "archive_generator": {"per_page": 20, "yearly": true, "monthly": true},
            "tag_generator": {"per_page": 10, "order_by": "-date"},
            "category_generator": {"per_page": 10, "order_by": "-date"}
        }));
        // Merge nested generator defaults for missing per_page keys.
        for key in ["index_generator", "archive_generator", "tag_generator", "category_generator"] {
            let defaults = json!({"per_page": 10, "order_by": "-date"});
            if let Some(obj) = site_config.get_mut(key).and_then(Value::as_object_mut) {
                for (k, v) in defaults.as_object().unwrap() {
                    obj.entry(k.clone()).or_insert_with(|| v.clone());
                }
            }
        }

        let theme_name = site_config.get("theme").and_then(Value::as_str).unwrap_or("icarus");
        let theme_dir = base_dir.join("themes").join(theme_name);
        let mut theme_config = json!({});
        let theme_dir_cfg = theme_dir.join("_config.yml");
        if theme_dir_cfg.exists() {
            shallow_merge(&mut theme_config, &load_yaml(&theme_dir_cfg)?);
        }
        let root_theme_cfg = base_dir.join(format!("_config.{theme_name}.yml"));
        if root_theme_cfg.exists() {
            shallow_merge(&mut theme_config, &load_yaml(&root_theme_cfg)?);
        }
        if let Some(tc) = site_config.get("theme_config") {
            shallow_merge(&mut theme_config, tc);
        }

        let mut base_config = site_config.clone();
        shallow_merge(&mut base_config, &theme_config);

        let per_page_index = get_per_page(&site_config, "index_generator", 10);
        let per_page_archive = get_per_page(&site_config, "archive_generator", 20);
        let per_page_tag = get_per_page(&site_config, "tag_generator", 10);
        let per_page_cat = get_per_page(&site_config, "category_generator", 10);
        let pagination_dir = str_cfg(&site_config, "pagination_dir", "page");
        let tag_dir = str_cfg(&site_config, "tag_dir", "tags");
        let archive_dir = str_cfg(&site_config, "archive_dir", "archives");
        let category_dir = str_cfg(&site_config, "category_dir", "categories");

        // Load posts in deterministic filename order, then sort by date descending.
        let posts_dir = base_dir.join("source").join("_posts");
        let mut post_files: Vec<PathBuf> = Vec::new();
        for entry in fs::read_dir(&posts_dir).with_context(|| format!("read {}", posts_dir.display()))? {
            let path = entry?.path();
            if path.extension().and_then(|s| s.to_str()) == Some("md") {
                if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
                    if !name.starts_with('_') && !name.starts_with('.') {
                        post_files.push(path);
                    }
                }
            }
        }
        post_files.sort_by_key(|p| p.file_stem().map(|s| s.to_os_string()));

        let site_tz = crate::util::site_tz(Some(&site_config));
        let permalink_rule = site_config.get("permalink").and_then(Value::as_str).unwrap_or(":slug.html").to_owned();
        let site_url = site_config.get("url").and_then(Value::as_str).unwrap_or("").trim_end_matches('/').to_owned();
        let updated_option = site_config.get("updated_option").and_then(Value::as_str).unwrap_or("empty").to_owned();

        let mut raw_posts = Vec::new();
        for file in &post_files {
            let text = fs::read_to_string(file)?;
            let (fm, raw_md) = parse(&text).map_err(|e| anyhow!("{}: {e}", file.display()))?;
            let slug = fm.get("slug").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)
                .unwrap_or_else(|| file.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_owned());
            let title = fm.get("title").and_then(Value::as_str).map(str::to_owned).unwrap_or_else(|| slug.clone());
            let layout = fm.get("layout").and_then(Value::as_str).unwrap_or_else(|| {
                site_config.get("default_layout").and_then(Value::as_str).unwrap_or("post")
            }).to_string();
            let date = parse_date_value_in_tz(fm.get("date"), site_tz).or_else(|| file_mtime_utc(file)).unwrap_or_else(Utc::now);
            let updated = if let Some(u) = parse_date_value_in_tz(fm.get("updated"), site_tz) {
                Some(u)
            } else if updated_option == "date" {
                Some(date)
            } else if updated_option == "empty" {
                None
            } else {
                file_mtime_utc(file)
            };
            let path = permalink_rule
                .replace(":slug", &slug)
                .replace(":title", &title)
                .replace(":year", &format!("{:04}", date.with_timezone(&site_tz).year()))
                .replace(":month", &format!("{:02}", date.with_timezone(&site_tz).month()))
                .replace(":day", &format!("{:02}", date.with_timezone(&site_tz).day()));
            let path = path.trim_start_matches('/').to_string();
            let permalink = if let Some(p) = fm.get("permalink").and_then(Value::as_str) {
                p.to_string()
            } else {
                format!("{site_url}/{path}")
            };

            let tag_names = normalize_str_list(&fm, "tags", "tag");
            let tags = make_tag_refs(tag_names, &tag_dir, &site_config, engine)?;
            let cat_names = normalize_str_list(&fm, "categories", "category");
            let categories = make_tag_refs(cat_names, &category_dir, &site_config, engine)?;

            let rendered = render_markdown(engine, &raw_md, &site_config, &path)?;
            let external_cfg = site_config.get("external_link");
            let ext_enabled = external_cfg.and_then(|e| e.get("enable")).and_then(Value::as_bool).unwrap_or(true);
            let ext_field_ok = match external_cfg.and_then(|e| e.get("field")) {
                Some(Value::String(s)) => s == "post",
                Some(Value::Array(a)) => a.iter().any(|v| v.as_str() == Some("post")),
                _ => true,
            };
            let linked = if ext_enabled && ext_field_ok {
                let exclude = external_cfg.and_then(|e| e.get("exclude")).and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect::<Vec<_>>())
                    .unwrap_or_default();
                apply_external_links(&rendered, &site_url, &exclude)
            } else {
                rendered
            };
            let explicit_excerpt = fm.get("excerpt").and_then(Value::as_str).filter(|s| !s.is_empty());
            let (content, excerpt, _more) = extract_excerpt(&linked, explicit_excerpt);

            let cover = fm.get("cover").and_then(Value::as_str).map(str::to_owned);
            let thumbnail = fm.get("thumbnail").and_then(Value::as_str).map(str::to_owned);
            let photos = match fm.get("photos") {
                Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
                Some(Value::String(s)) => vec![s.clone()],
                _ => Vec::new(),
            };

            raw_posts.push(Post {
                fm, title, slug, path, permalink, date, updated,
                raw: raw_md, content, excerpt, tags, categories, cover, thumbnail,
                link: None,
                author: None, // filled below from fm string
                description: None, photos, layout,
            });
            let last = raw_posts.last_mut().unwrap();
            last.author = last.fm.get("author").and_then(Value::as_str).map(str::to_owned);
            last.description = last.fm.get("description").and_then(Value::as_str).map(str::to_owned);
        }

        // Newest first; tie-break by path for full determinism.
        raw_posts.sort_by(|a, b| b.date.cmp(&a.date).then_with(|| a.path.cmp(&b.path)));
        let posts = raw_posts;

        // Aggregate tags (case-sensitive, like Hexo Tag model) and categories.
        let tags = aggregate_tags(&posts, &tag_dir, &site_config, engine, per_page_tag, true)?;
        let categories = aggregate_tags(&posts, &category_dir, &site_config, engine, per_page_cat, false)?;

        // Source pages (outside _posts/_drafts).
        let source_dir = base_dir.join("source");
        let mut page_files = Vec::new();
        for entry in WalkDir::new(&source_dir).sort_by_file_name() {
            let entry = entry?;
            if !entry.file_type().is_file() { continue; }
            let rel = entry.path().strip_prefix(&source_dir).unwrap();
            let components: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
            if components.iter().any(|c| c.starts_with('_') || c.starts_with('.')) {
                continue;
            }
            if entry.path().extension().and_then(|s| s.to_str()) != Some("md") {
                continue;
            }
            page_files.push((rel.to_path_buf(), entry.path().to_path_buf()));
        }
        page_files.sort_by(|a, b| a.0.cmp(&b.0));
        let mut source_pages = Vec::new();
        for (rel, full) in page_files {
            let text = fs::read_to_string(&full)?;
            let (fm, raw_md) = parse(&text).map_err(|e| anyhow!("{}: {e}", full.display()))?;
            let rel_no_ext = rel.with_extension("");
            let rel_str = rel_no_ext.to_string_lossy().replace('\\', "/");
            let page_path = if rel_str == "index" || rel_str.ends_with("/index") {
                format!("{rel_str}.html")
            } else {
                format!("{rel_str}/index.html")
            };
            let title = fm.get("title").and_then(Value::as_str).map(str::to_owned).unwrap_or_default();
            let layout = fm.get("layout").and_then(Value::as_str).unwrap_or("page").to_string();
            let rendered = render_markdown(engine, &raw_md, &site_config, &page_path)?;
            let (content, _ex, _more) = extract_excerpt(&rendered, None);
            let tag_names = normalize_str_list(&fm, "tags", "tag");
            let tags = make_tag_refs(tag_names, &tag_dir, &site_config, engine)?;
            let cover = fm.get("cover").and_then(Value::as_str).map(str::to_owned);
            let p_date = parse_date_value_in_tz(fm.get("date"), site_tz);
            let p_updated = parse_date_value_in_tz(fm.get("updated"), site_tz);
            source_pages.push(SourcePage {
                fm, title, layout, permalink: format!("{site_url}/{page_path}"), path: page_path,
                raw: raw_md, content,
                date: p_date, updated: p_updated,
                tags, cover,
            });
        }

        Ok(Self {
            base_dir, theme_dir, site_config, theme_config, base_config,
            posts, source_pages, tags, categories,
            per_page_index, per_page_archive, per_page_tag,
            pagination_dir, archive_dir, tag_dir, category_dir,
        })
    }

    pub fn permalink_path(&self, page_path: &str) -> Option<String> {
        Some(format!("{}/{}", self.site_config.get("url")?.as_str()?.trim_end_matches('/'), page_path))
    }
}

fn file_mtime_utc(path: &Path) -> Option<DateTime<Utc>> {
    fs::metadata(path).ok()?.modified().ok().map(DateTime::<Utc>::from)
}

fn str_cfg(config: &Value, key: &str, default: &str) -> String {
    config.get(key).and_then(Value::as_str).unwrap_or(default).trim_end_matches('/').to_string()
}

fn get_per_page(config: &Value, section: &str, default: usize) -> usize {
    config.get(section).and_then(|s| s.get("per_page")).and_then(Value::as_u64)
        .map(|n| n as usize).unwrap_or(default)
}

fn render_markdown(engine: &MarkdownEngine, raw: &str, config: &Value, post_path: &str) -> Result<String> {
    let md = config.get("markdown");
    let plugins: Vec<Value> = md.and_then(|m| m.get("plugins")).and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(|p| {
            if let Some(s) = p.as_str() { Some(json!(s)) }
            else { p.get("name").cloned() }
        }).collect()).unwrap_or_default();
    let mut cfg = json!({
        "markdownRender": md.and_then(|m| m.get("render")).cloned().unwrap_or_else(|| json!({"html": true, "xhtmlOut": false, "breaks": true, "linkify": true, "typographer": true})),
        "markdownPlugins": plugins,
        "highlight": config.get("highlight").cloned().unwrap_or_else(|| json!({"enable": true})),
        "postPath": post_path
    });
    if let Some(anchors) = md.and_then(|m| m.get("anchors")) {
        if !anchors.is_null() { cfg["anchors"] = anchors.clone(); }
    }
    if let Some(preset) = md.and_then(|m| m.get("preset")) { cfg["preset"] = preset.clone(); }
    if let Some(er) = md.and_then(|m| m.get("enable_rules")) { cfg["enableRules"] = er.clone(); }
    if let Some(dr) = md.and_then(|m| m.get("disable_rules")) { cfg["disableRules"] = dr.clone(); }
    engine.render(raw, &cfg)
}

fn make_tag_refs(names: Vec<String>, dir: &str, config: &Value, engine: &MarkdownEngine) -> Result<Vec<TagRef>> {
    let map_table = if dir == str_cfg(config, "tag_dir", "tags") {
        config.get("tag_map").and_then(Value::as_object)
    } else {
        config.get("category_map").and_then(Value::as_object)
    };
    let mut out = Vec::new();
    for raw_name in names {
        let mapped = map_table.and_then(|m| m.get(&raw_name).and_then(Value::as_str)).unwrap_or(&raw_name);
        let name = mapped.to_string();
        let slug = engine.slugize(&name)?;
        let path = format!("{dir}/{slug}/");
        out.push(TagRef { name, slug, path });
    }
    Ok(out)
}

fn aggregate_tags(
    posts: &[Post], dir: &str, _config: &Value, engine: &MarkdownEngine,
    _per_page: usize, is_tag: bool,
) -> Result<Vec<Tag>> {
    let mut map: BTreeMap<String, Tag> = BTreeMap::new();
    for (idx, post) in posts.iter().enumerate() {
        let refs = if is_tag { &post.tags } else { &post.categories };
        for t in refs {
            let entry = map.entry(t.name.clone()).or_insert_with(|| Tag {
                name: t.name.clone(), slug: t.slug.clone(), path: format!("{dir}/{}/", t.slug), posts: Vec::new(),
            });
            if !entry.posts.contains(&idx) {
                entry.posts.push(idx);
            }
        }
    }
    let _ = engine;
    Ok(map.into_values().filter(|t| !t.posts.is_empty()).collect())
}

/// Builds the tag list used for rendering and routes.
/// In compat mode: exact case-sensitive 102 tags and their original paths.
/// In improved mode: tags whose slugs differ only by case are merged under a lowercase slug,
/// and non-canonical alias routes are returned separately for redirect pages.
pub fn build_tag_views(model: &SiteModel, improved: bool) -> (Vec<TagView>, Vec<(String, String)>) {
    if !improved {
        return (model.tags.iter().map(|t| TagView {
            display_name: t.name.clone(), canonical_name: t.name.clone(),
            slug: t.slug.clone(), path: t.path.clone(), posts: t.posts.clone(),
            original_names: vec![t.name.clone()],
        }).collect(), Vec::new());
    }

    let mut groups: Vec<Vec<&Tag>> = Vec::new();
    let mut key_to_idx: HashMap<String, usize> = HashMap::new();
    for t in &model.tags {
        let key = t.slug.to_lowercase();
        if let Some(&gi) = key_to_idx.get(&key) {
            groups[gi].push(t);
        } else {
            key_to_idx.insert(key, groups.len());
            groups.push(vec![t]);
        }
    }
    let mut views = Vec::new();
    let mut aliases = Vec::new();
    for group in groups {
        if group.len() == 1 {
            let t = group[0];
            views.push(TagView {
                display_name: t.name.clone(), canonical_name: t.name.clone(),
                slug: t.slug.clone(), path: t.path.clone(), posts: t.posts.clone(),
                original_names: vec![t.name.clone()],
            });
            continue;
        }
        // Colliding case variants: canonical URL uses lowercase slug; display name picks
        // highest post count then alphabetical (deterministic). Prefer lowercase slug form
        // as display name for tidy URLs if counts tie.
        let mut sorted_refs = group.clone();
        sorted_refs.sort_by(|a, b| b.posts.len().cmp(&a.posts.len())
            .then_with(|| a.slug.cmp(&b.slug)));
        let display = sorted_refs[0].name.clone();
        let slug = group[0].slug.to_lowercase();
        let path = format!("{}/", model.tag_dir.join_slug(&slug));
        let mut merged_posts: Vec<usize> = Vec::new();
        let mut names = Vec::new();
        for t in &group {
            for &p in &t.posts {
                if !merged_posts.contains(&p) { merged_posts.push(p); }
            }
            names.push(t.name.clone());
        }
        merged_posts.sort_by(|&a, &b| model.posts[b].date.cmp(&model.posts[a].date));
        for t in &group {
            if t.slug != slug {
                aliases.push((format!("{}/index.html", t.path.trim_end_matches('/')), path.clone()));
            }
        }
        views.push(TagView {
            display_name: display.clone(), canonical_name: display, slug, path,
            posts: merged_posts, original_names: names,
        });
    }
    views.sort_by(|a, b| a.display_name.cmp(&b.display_name));
    aliases.sort();
    (views, aliases)
}

impl SiteModel {
    pub fn tag_path_for(&self, name: &str, views: &[TagView], improved: bool) -> String {
        if improved {
            for v in views {
                if v.original_names.iter().any(|n| n == name) {
                    return v.path.clone();
                }
            }
        }
        self.tags.iter().find(|t| t.name == name).map(|t| t.path.clone())
            .unwrap_or_else(|| format!("{}/", self.tag_dir))
    }
}

pub trait JoinSlug {
    fn join_slug(&self, slug: &str) -> String;
}
impl JoinSlug for String {
    fn join_slug(&self, slug: &str) -> String {
        format!("{}/{}", self.trim_end_matches('/'), slug)
    }
}

#[derive(Debug, Clone)]
pub struct TagView {
    pub display_name: String,
    pub canonical_name: String,
    pub slug: String,
    pub path: String,
    pub posts: Vec<usize>,
    pub original_names: Vec<String>,
}

impl TagView {
    pub fn as_url(&self) -> String {
        format!("/{}", self.path)
    }
}

/// URL helper bound to model base_config (for templates outside pagination objects).
pub fn model_url_for(model: &SiteModel, path: &str) -> String {
    url_for(path, &model.base_config)
}
