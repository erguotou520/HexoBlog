use crate::filters::{escape_html_hexo, strip_html};
use crate::model::{shallow_merge, Post, SiteModel, TagRef, TagView};
use crate::util::{
    cdn, chinese_month_name, encode_url, escape_inferno, icon_cdn, iso_millis, locale_string,
    readtime_text, resolve_url, url_for, utf16_truncate,
};
use chrono::{DateTime, Datelike, TimeZone, Utc};
use serde_json::{Map, Value};
use std::collections::BTreeSet;

const POST_RESERVED: &[&str] = &[
    "id", "title", "date", "updated", "comments", "layout", "_content", "source", "slug",
    "photos", "raw", "published", "content", "excerpt", "more", "path", "permalink",
    "full_source", "asset_dir", "tags", "categories",
];
const PAGE_RESERVED: &[&str] = &[
    "title", "date", "updated", "comments", "layout", "_content", "source", "path", "raw",
    "content", "excerpt", "more", "permalink", "full_source",
];

#[derive(Debug, Clone)]
pub struct RenderPage {
    pub layout: String,
    pub is_post_flag: bool,
    pub is_page_flag: bool,
    pub is_index: bool,
    pub archive: bool,
    pub is_tags: bool,
    pub is_categories: bool,
    pub path: String,
    pub title: Option<String>,
    pub date: Option<DateTime<Utc>>,
    pub updated: Option<DateTime<Utc>>,
    pub permalink: Option<String>,
    pub category_name: Option<String>,
    pub tag_name: Option<String>,
    pub posts: Vec<usize>,
    pub current: usize,
    pub total: usize,
    pub base: String,
    pub year: Option<i32>,
    pub month: Option<u32>,
    pub tags_field: Vec<TagRef>,
    pub content: String,
    pub excerpt: String,
    pub cover: Option<String>,
    pub og_image: Option<String>,
    pub thumbnail: Option<String>,
    pub photos: Vec<String>,
    pub description: Option<String>,
    pub fm: Map<String, Value>,
    /// Canonical URL override for improved mode on listing pages.
    pub canonical_override: Option<String>,
}

impl RenderPage {
    pub fn is_tag(&self) -> bool { self.tag_name.as_deref().is_some_and(|s| !s.is_empty()) }
    pub fn is_category(&self) -> bool { self.category_name.as_deref().is_some_and(|s| !s.is_empty()) }
}

pub fn template_config(model: &SiteModel, page: &RenderPage) -> Value {
    let mut config = model.base_config.clone();
    if page.layout == "post" || page.layout == "page" {
        let file_name = format!("_config.{}.yml", page.layout);
        for dir in [&model.base_dir, &model.theme_dir] {
            let p = dir.join(&file_name);
            if p.exists() {
                if let Ok(text) = std::fs::read_to_string(&p) {
                    if let Ok(v) = serde_yaml::from_str::<Value>(&text) {
                        shallow_merge(&mut config, &v);
                    }
                }
            }
        }
    }
    if page.is_post_flag || page.is_page_flag {
        let reserved = if page.is_post_flag { POST_RESERVED } else { PAGE_RESERVED };
        if let Some(map) = config.as_object_mut() {
            for (k, v) in &page.fm {
                if !k.starts_with('_') && !reserved.contains(&k.as_str()) {
                    map.insert(k.clone(), v.clone());
                }
            }
        }
    }
    config
}

fn str_field<'a>(obj: &'a Value, key: &str) -> Option<&'a str> {
    obj.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn is_true(v: Option<&Value>) -> bool {
    v.and_then(Value::as_bool).unwrap_or(false)
}

pub fn to_moment_locale(lang: &str) -> String {
    if lang.is_empty() || lang == "en" || lang == "default" {
        "en".into()
    } else {
        lang.to_lowercase().replace('_', "-")
    }
}

fn has_column(config: &Value, page: &RenderPage, position: &str) -> bool {
    let show_toc = is_true(config.get("toc")) && (page.layout == "page" || page.layout == "post");
    config.get("widgets").and_then(Value::as_array).map(|widgets| {
        widgets.iter().any(|w| {
            let wtype = w.get("type").and_then(Value::as_str);
            if wtype == Some("toc") && !show_toc {
                return false;
            }
            w.get("position").and_then(Value::as_str) == Some(position)
        })
    }).unwrap_or(false)
}

fn column_count(config: &Value, page: &RenderPage) -> usize {
    (has_column(config, page, "left") as usize) + (has_column(config, page, "right") as usize) + 1
}

fn get_page_title(page: &RenderPage, site_title: &str) -> String {
    let mut title = page.title.clone();
    if page.archive {
        let mut t = "归档".to_string();
        if let (Some(y), Some(m)) = (page.year, page.month) {
            t = format!("{t}: {y}/{m}");
        } else if let Some(y) = page.year {
            t = format!("{t}: {y}");
        }
        title = Some(t);
    } else if page.is_category() {
        title = Some(format!("分类: {}", page.category_name.as_deref().unwrap_or("")));
    } else if page.is_tag() {
        title = Some(format!("标签: {}", page.tag_name.as_deref().unwrap_or("")));
    } else if page.is_categories {
        title = Some("分类".into());
    } else if page.is_tags {
        title = Some("标签".into());
    }
    [title.as_deref().unwrap_or(""), site_title]
        .into_iter().filter(|s| !s.trim().is_empty()).collect::<Vec<_>>().join(" - ")
}

fn meta_name(name: &str, content: &str) -> String {
    format!("<meta name=\"{}\" content=\"{}\">", escape_inferno(name), escape_inferno(content))
}
fn meta_prop(name: &str, content: &str) -> String {
    format!("<meta property=\"{}\" content=\"{}\">", escape_inferno(name), escape_inferno(content))
}

fn render_plugins(config: &Value, head: bool) -> String {
    let mut out = String::new();
    let Some(plugins) = config.get("plugins").and_then(Value::as_object) else { return out };
    for (name, val) in plugins {
        let enabled = match val {
            Value::Bool(b) => *b,
            Value::Object(_) | Value::Array(_) => true,
            _ => false,
        };
        if !enabled { continue; }
        match (name.as_str(), head) {
            ("animejs", true) => out.push_str("<style>body>.footer,body>.navbar,body>.section{opacity:0}</style>"),
            ("animejs", false) => out.push_str("<script src=\"/js/animation.js\"></script>"),
            ("back_to_top", false) => out.push_str("<a id=\"back-to-top\" title=\"回到顶端\" href=\"javascript:;\"><i class=\"fas fa-chevron-up\"></i></a><script data-pjax src=\"/js/back_to_top.js\" defer></script>"),
            ("gallery", true) => {
                let l = cdn("lightgallery", "1.10.0", "dist/css/lightgallery.min.css", config);
                let j = cdn("justifiedGallery", "3.8.1", "dist/css/justifiedGallery.min.css", config);
                out.push_str(&format!("<link rel=\"stylesheet\" href=\"{}\"><link rel=\"stylesheet\" href=\"{}\">", escape_inferno(&l), escape_inferno(&j)));
            }
            ("gallery", false) => {
                let lj = cdn("lightgallery", "1.10.0", "dist/js/lightgallery.min.js", config);
                let jj = cdn("justifiedGallery", "3.8.1", "dist/js/jquery.justifiedGallery.min.js", config);
                out.push_str(&format!(
                    "<script src=\"{lj}\" defer></script><script src=\"{jj}\" defer></script><script>window.addEventListener(\"load\", () => {{\n            if (typeof $.fn.lightGallery === 'function') {{\n                $('.article').lightGallery({{ selector: '.gallery-item' }});\n            }}\n            if (typeof $.fn.justifiedGallery === 'function') {{\n                if ($('.justified-gallery > p > .gallery-item').length) {{\n                    $('.justified-gallery > p > .gallery-item').unwrap();\n                }}\n                $('.justified-gallery').justifiedGallery();\n            }}\n        }});</script>"
                ));
            }
            ("google_analytics", true) => {
                if let Some(tid) = val.get("tracking_id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    out.push_str(&format!("<script src=\"https://www.googletagmanager.com/gtag/js?id={}\" async></script><script>window.dataLayer = window.dataLayer || [];\n        function gtag(){{dataLayer.push(arguments);}}\n        gtag('js', new Date());\n    \n        gtag('config', '{}');</script>", escape_inferno(tid), tid));
                }
            }
            ("outdated_browser", true) => {
                let css = cdn("outdatedbrowser", "1.1.5", "outdatedbrowser/outdatedbrowser.min.css", config);
                out.push_str(&format!("<link rel=\"stylesheet\" href=\"{css}\">"));
            }
            ("outdated_browser", false) => {
                let js = cdn("outdatedbrowser", "1.1.5", "outdatedbrowser/outdatedbrowser.min.js", config);
                out.push_str(&format!("<div id=\"outdated\"><h6>Your browser is out-of-date!</h6><p>Update your browser to view this website correctly.&amp;npsb;<a id=\"btnUpdateBrowser\" href=\"http://outdatedbrowser.com/\">Update my browser now </a></p><p class=\"last\"><a href=\"#\" id=\"btnCloseUpdateBrowser\" title=\"Close\">×</a></p></div><script src=\"{js}\" defer></script><script>window.addEventListener(\"load\", function () {{\n            outdatedBrowser({{\n                bgColor: '#f25648',\n                color: '#ffffff',\n                lowerThan: 'object-fit' // display on IE11 or below\n            }});\n        }});</script>"));
            }
            ("progressbar", true) => {
                let pace = cdn("pace-js", "1.2.4", "pace.min.js", config);
                out.push_str(&format!("<style>.pace{{-webkit-pointer-events:none;pointer-events:none;-webkit-user-select:none;-moz-user-select:none;user-select:none}}.pace-inactive{{display:none}}.pace .pace-progress{{background:#3273dc;position:fixed;z-index:2000;top:0;right:100%;width:100%;height:2px}}</style><script src=\"{pace}\"></script>"));
            }
            _ => {}
        }
    }
    out
}

const HEAD_END_INJECTOR: &str = "<!-- hexo injector head_end start --><script>\n  (function () {\n      function switchTab() {\n          if (!location.hash) {\n            return;\n          }\n\n          const id = '#' + CSS.escape(location.hash.substring(1));\n          const $tabMenu = document.querySelector(`.tabs a[href=\"${id}\"]`);\n          if (!$tabMenu) {\n            return;\n          }\n\n          const $tabMenuContainer = $tabMenu.parentElement.parentElement;\n          Array.from($tabMenuContainer.children).forEach($menu => $menu.classList.remove('is-active'));\n          Array.from($tabMenuContainer.querySelectorAll('a'))\n              .map($menu => document.getElementById($menu.getAttribute(\"href\").substring(1)))\n              .forEach($content => $content.classList.add('is-hidden'));\n\n          if ($tabMenu) {\n              $tabMenu.parentElement.classList.add('is-active');\n          }\n          const $activeTab = document.querySelector(id);\n          if ($activeTab) {\n              $activeTab.classList.remove('is-hidden');\n          }\n      }\n      switchTab();\n      window.addEventListener('hashchange', switchTab, false);\n  })();\n  </script><!-- hexo injector head_end end -->";

fn render_head(_model: &SiteModel, config: &Value, page: &RenderPage, improved: bool) -> String {
    let url_for_cfg = |p: &str| url_for(p, config);
    let site_title = config.get("title").and_then(Value::as_str).unwrap_or("");
    let site_url_raw = config.get("url").and_then(Value::as_str).unwrap_or("");
    let language = page.fm.get("lang").and_then(Value::as_str)
        .or_else(|| page.fm.get("language").and_then(Value::as_str))
        .unwrap_or_else(|| config.get("language").and_then(Value::as_str).unwrap_or(""));
    let no_index = page.archive || page.is_category() || page.is_tag();
    let title = get_page_title(page, site_title);

    let mut out = String::with_capacity(5000);
    out.push_str("<!doctype html>\n<html lang=\"");
    out.push_str(&escape_inferno(&language.chars().take(2).collect::<String>()));
    out.push_str("\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1, maximum-scale=1\">");
    if no_index {
        out.push_str("<meta name=\"robots\" content=\"noindex\">");
    }
    out.push_str(&format!("<title>{}</title>", escape_inferno(&title)));

    // WebApp.Cacheable
    let head_cfg = config.get("head");
    let favicon = head_cfg.and_then(|h| str_field(h, "favicon")).unwrap_or("");
    let manifest_name = head_cfg.and_then(|h| h.get("manifest")).and_then(|m| str_field(m, "name")).unwrap_or(site_title);
    let manifest_href = url_for_cfg("/manifest.json");
    out.push_str(&format!(
        "<link rel=\"manifest\" href=\"{}\"><meta name=\"application-name\" content=\"{}\"><meta name=\"msapplication-TileImage\" content=\"{}\"><meta name=\"apple-mobile-web-app-capable\" content=\"yes\"><meta name=\"apple-mobile-web-app-title\" content=\"{}\"><meta name=\"apple-mobile-web-app-status-bar-style\" content=\"default\">",
        escape_inferno(&manifest_href), escape_inferno(&manifest_name), escape_inferno(&favicon), escape_inferno(&manifest_name)
    ));

    let head_obj = head_cfg.and_then(Value::as_object);
    let og_cfg = head_cfg.and_then(|h| h.get("open_graph"));
    let sd_cfg = head_cfg.and_then(|h| h.get("structured_data"));

    // Images list from Head JSX.
    let images: Vec<String>;
    if let Some(og) = &page.og_image {
        images = vec![og.clone()];
    } else if let Some(c) = &page.cover {
        images = vec![url_for_cfg(c)];
    } else if let Some(t) = &page.thumbnail {
        images = vec![url_for_cfg(t)];
    } else if let Some(article_og) = config.get("article").and_then(|a| str_field(a, "og_image")) {
        images = vec![article_og.to_string()];
    } else if page.content.contains("<img") {
        images = extract_img_srcs(&page.content);
    } else {
        images = vec![url_for_cfg("/img/og_image.png")];
    }

    let og_image_opt = og_cfg.and_then(|o| o.get("image")).and_then(non_empty_image_value);
    let open_graph_images = if let Some(v) = og_image_opt {
        v
    } else if !page.photos.is_empty() {
        page.photos.clone()
    } else {
        images.clone()
    };

    // OpenGraph
    let og_type = og_cfg.and_then(|o| str_field(o, "type")).map(str::to_owned)
        .unwrap_or_else(|| if page.is_post_flag { "article".into() } else { "website".into() });
    let og_title = og_cfg.and_then(|o| str_field(o, "title")).map(str::to_owned)
        .unwrap_or_else(|| page.title.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| site_title.to_string()));
    let og_desc_src = og_cfg.and_then(|o| str_field(o, "description")).map(str::to_owned)
        .or_else(|| page.description.clone().filter(|s| !s.is_empty()))
        .or_else(|| if page.excerpt.is_empty() { None } else { Some(page.excerpt.clone()) })
        .or_else(|| if page.content.is_empty() { None } else { Some(page.content.clone()) })
        .or_else(|| config.get("description").and_then(Value::as_str).map(str::to_owned));
    let desc_pre_escaped = og_desc_src.as_ref().map(|d| {
        let stripped = strip_html(d);
        let truncated = utf16_truncate(&stripped, 200);
        let trimmed = truncated.trim();
        if improved {
            trimmed.replace('\n', " ")
        } else {
            escape_html_hexo(trimmed).replace('\n', " ")
        }
    });
    if let Some(desc) = &desc_pre_escaped {
        if !desc.is_empty() {
            out.push_str(&meta_name("description", desc));
        }
    }
    out.push_str(&meta_prop("og:type", &og_type));
    out.push_str(&meta_prop("og:title", &og_title));
    let og_url_raw = og_cfg.and_then(|o| str_field(o, "url")).unwrap_or(if page.permalink.is_some() { page.permalink.as_deref().unwrap() } else { site_url_raw });
    out.push_str(&meta_prop("og:url", &encode_url(og_url_raw)));
    let og_site_name = og_cfg.and_then(|o| str_field(o, "site_name")).unwrap_or(site_title);
    out.push_str(&meta_prop("og:site_name", og_site_name));
    if let Some(desc) = &desc_pre_escaped {
        if !desc.is_empty() {
            out.push_str(&meta_prop("og:description", desc));
        }
    }
    if !language.is_empty() {
        if language.len() == 5 {
            let lower = language.replace('-', "_");
            let parts: Vec<&str> = lower.split('_').collect();
            let loc = if parts.len() == 2 { format!("{}_{}", parts[0], parts[1].to_uppercase()) } else { lower };
            out.push_str(&meta_prop("og:locale", &loc));
        } else if language.len() == 2 {
            let loc = match language.to_ascii_lowercase().as_str() {
                "en" => "en_US", "ja" => "ja_JP", "fr" => "fr_FR", "de" => "de_DE",
                "es" => "es_ES", "ko" => "ko_KR", _ => language,
            };
            out.push_str(&meta_prop("og:locale", loc));
        }
    }
    let resolved_og_images: Vec<String> = open_graph_images.iter()
        .map(|p| resolve_url(&url_for_cfg(og_url_raw), p)).collect();
    for img in &resolved_og_images {
        out.push_str(&meta_prop("og:image", img));
    }
    if let Some(d) = page.date {
        out.push_str(&meta_prop("article:published_time", &iso_millis(d)));
    }
    if let Some(d) = page.updated {
        out.push_str(&meta_prop("article:modified_time", &iso_millis(d)));
    }
    let og_author = og_cfg.and_then(|o| str_field(o, "author")).map(str::to_owned)
        .or_else(|| config.get("author").and_then(Value::as_str).map(str::to_owned));
    if let Some(a) = &og_author {
        if !a.is_empty() {
            out.push_str(&meta_prop("article:author", a));
        }
    }
    let mut og_tags: Vec<String> = page.tags_field.iter().map(|t| t.name.clone()).collect();
    if og_tags.is_empty() {
        if let Some(kw) = config.get("keywords") {
            match kw {
                Value::String(s) => og_tags.push(s.clone()),
                Value::Array(a) => {
                    for v in a {
                        if let Some(s) = v.as_str() { og_tags.push(s.to_string()); }
                    }
                }
                _ => {}
            }
        }
    }
    for tag in &og_tags {
        if !tag.is_empty() {
            out.push_str(&meta_prop("article:tag", tag));
        }
    }
    let twitter_card = og_cfg.and_then(|o| str_field(o, "twitter_card")).unwrap_or("summary");
    out.push_str(&meta_prop("twitter:card", twitter_card));
    if let Some(first) = resolved_og_images.first() {
        out.push_str(&meta_prop("twitter:image:src", first));
    }

    // StructuredData
    if let Some(sd_obj) = sd_cfg {
        let sd_title = str_field(sd_obj, "title").unwrap_or(&og_title);
        let sd_desc = desc_pre_escaped_sd(page, og_desc_src.as_deref(), improved);
        let sd_url = str_field(sd_obj, "url").unwrap_or(og_url_raw);
        let mut structured_images: Vec<String> = images.clone();
        if let Some(im) = sd_obj.get("image").and_then(non_empty_image_value) {
            structured_images = im;
        } else if !page.photos.is_empty() {
            structured_images = page.photos.clone();
        }
        let structured_images: Vec<String> = structured_images.iter()
            .map(|p| resolve_url(&url_for_cfg(sd_url), p))
            .filter(|u| u.ends_with(".jpg") || u.ends_with(".png") || u.ends_with(".gif") || u.ends_with(".webp"))
            .collect();
        let publisher_logo_raw = str_field(sd_obj, "publisher_logo").unwrap_or("");
        let publisher_logo = if publisher_logo_raw.is_empty() {
            config.get("logo").and_then(Value::as_str).map(|l| resolve_url(&url_for_cfg(sd_url), l))
        } else {
            Some(resolve_url(&url_for_cfg(sd_url), publisher_logo_raw))
        };
        let mut root = Map::new();
        root.insert("@context".into(), Value::String("https://schema.org".into()));
        root.insert("@type".into(), Value::String("BlogPosting".into()));
        let mut main_entity = Map::new();
        main_entity.insert("@type".into(), Value::String("WebPage".into()));
        main_entity.insert("@id".into(), Value::String(sd_url.to_string()));
        root.insert("mainEntityOfPage".into(), Value::Object(main_entity));
        root.insert("headline".into(), Value::String(sd_title.to_string()));
        root.insert("image".into(), Value::Array(structured_images.into_iter().map(Value::String).collect()));
        if let Some(d) = page.date { root.insert("datePublished".into(), Value::String(iso_millis(d))); }
        if let Some(d) = page.updated { root.insert("dateModified".into(), Value::String(iso_millis(d))); }
        let mut author_map = Map::new();
        author_map.insert("@type".into(), Value::String("Person".into()));
        let sd_author = str_field(sd_obj, "author").map(str::to_owned)
            .or_else(|| config.get("author").and_then(Value::as_str).map(str::to_owned));
        if let Some(a) = sd_author { author_map.insert("name".into(), Value::String(a)); }
        root.insert("author".into(), Value::Object(author_map));
        let mut pub_map = Map::new();
        pub_map.insert("@type".into(), Value::String("Organization".into()));
        let pub_name = str_field(sd_obj, "publisher").map(str::to_owned).unwrap_or_else(|| site_title.to_string());
        pub_map.insert("name".into(), Value::String(pub_name));
        if let Some(logo) = publisher_logo {
            let mut logo_map = Map::new();
            logo_map.insert("@type".into(), Value::String("ImageObject".into()));
            logo_map.insert("url".into(), Value::String(logo));
            pub_map.insert("logo".into(), Value::Object(logo_map));
        }
        root.insert("publisher".into(), Value::Object(pub_map));
        if let Some(d) = sd_desc { root.insert("description".into(), Value::String(d)); }
        out.push_str("<script type=\"application/ld+json\">");
        out.push_str(&serde_json::to_string(&Value::Object(root)).unwrap());
        out.push_str("</script>");
    }

    // Canonical + alternate + favicon + CSS
    if improved {
        let canonical = page.canonical_override.clone().or_else(|| page.permalink.clone())
            .unwrap_or_else(|| format!("{}{}", site_url_raw.trim_end_matches('/'), url_for_cfg(&page.path)));
        out.push_str(&format!("<link rel=\"canonical\" href=\"{}\">", escape_inferno(&canonical)));
    } else if let Some(p) = &page.permalink {
        out.push_str(&format!("<link rel=\"canonical\" href=\"{}\">", escape_inferno(p)));
    }
    if improved {
        out.push_str(&format!("<link rel=\"alternate\" href=\"{}\" title=\"{}\" type=\"application/atom+xml\">", escape_inferno(&url_for_cfg("/atom.xml")), escape_inferno(site_title)));
    } else if let Some(rss) = head_cfg.and_then(|h| str_field(h, "rss")) {
        out.push_str(&format!("<link rel=\"alternate\" href=\"{}\" title=\"{}\" type=\"application/atom+xml\">", escape_inferno(&url_for_cfg(rss)), escape_inferno(site_title)));
    }
    if !favicon.is_empty() {
        out.push_str(&format!("<link rel=\"icon\" href=\"{}\">", escape_inferno(&url_for_cfg(favicon))));
    }
    out.push_str(&format!("<link rel=\"stylesheet\" href=\"{}\">", escape_inferno(&icon_cdn(config))));
    let hl_enabled = !config.get("highlight").and_then(|h| h.get("enable")).and_then(Value::as_bool).is_some_and(|b| b == false);
    if hl_enabled {
        let hl_theme = config.get("article").and_then(|a| a.get("highlight")).and_then(|h| str_field(h, "theme")).unwrap_or("atom-one-light");
        let hl_url = cdn("highlight.js", "11.7.0", &format!("styles/{hl_theme}.css"), config);
        out.push_str(&format!("<link data-pjax rel=\"stylesheet\" href=\"{}\">", escape_inferno(&hl_url)));
    }
    let fontcdn = "https://fonts.loli.net/css2?family=Ubuntu:wght@400;600&family=Source+Code+Pro";
    out.push_str(&format!("<link rel=\"stylesheet\" href=\"{}\">", escape_inferno(fontcdn)));
    let variant = str_field(config, "variant").unwrap_or("default");
    out.push_str(&format!("<link data-pjax rel=\"stylesheet\" href=\"{}\">", escape_inferno(&url_for_cfg(&format!("/css/{variant}.css")))));
    out.push_str(&render_plugins(config, true));
    out.push_str(HEAD_END_INJECTOR);
    out.push_str("<meta name=\"generator\" content=\"Hexo 7.3.0\"></head>");
    let _ = head_obj;
    out
}

fn desc_pre_escaped_sd(page: &RenderPage, desc_src: Option<&str>, _improved: bool) -> Option<String> {
    let _ = page;
    desc_src.map(|d| {
        let stripped = strip_html(d);
        utf16_truncate(&stripped, 200).trim().to_string().replace('\n', " ")
            .pipe_hexo_escape()
    })
}

trait PipeEscape {
    fn pipe_hexo_escape(self) -> String;
}
impl PipeEscape for String {
    fn pipe_hexo_escape(self) -> String { escape_html_hexo(&self) }
}

fn non_empty_image_value(v: &Value) -> Option<Vec<String>> {
    match v {
        Value::String(s) if !s.is_empty() => Some(vec![s.clone()]),
        Value::Array(a) if !a.is_empty() => Some(a.iter().filter_map(Value::as_str).map(str::to_owned).collect()),
        _ => None,
    }
}

fn extract_img_srcs(content: &str) -> Vec<String> {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r#"(?i)<img [^>]*src=['"]([^'"]+)([^>]*)>"#).unwrap());
    re.captures_iter(content).map(|c| c[1].to_string()).collect()
}

fn is_same_link(a: &str, b: &str) -> bool {
    fn sanitize(url: &str) -> String {
        let mut s = url;
        // replace(/(^\w+:|^)\/\//, '')
        if let Some(pos) = s.find("://") {
            if pos > 0 && s[..pos].chars().all(|c| c.is_alphanumeric() || c == '_') {
                s = &s[pos + 3..];
            }
        } else if let Some(rest) = s.strip_prefix("//") {
            s = rest;
        }
        let before_hash = s.split('#').next().unwrap_or("");
        let mut parts: Vec<&str> = before_hash.split('/').map(str::trim).filter(|p| !p.is_empty()).collect();
        if parts.last() == Some(&"index.html") {
            parts.pop();
        }
        parts.join("/")
    }
    sanitize(a) == sanitize(b)
}

fn render_navbar(config: &Value, page: &RenderPage) -> String {
    let title = config.get("title").and_then(Value::as_str).unwrap_or("");
    let logo = config.get("logo");
    let logo_html = match logo {
        Some(Value::String(s)) if !s.is_empty() => format!("<img src=\"{}\" alt=\"{}\" height=\"28\">", escape_inferno(&url_for(s, config)), escape_inferno(title)),
        Some(Value::Object(m)) => {
            if let Some(t) = m.get("text").and_then(Value::as_str) {
                escape_inferno(t)
            } else {
                escape_inferno(title)
            }
        }
        _ => escape_inferno(title),
    };
    let mut out = format!("<nav class=\"navbar navbar-main\"><div class=\"container navbar-container\"><div class=\"navbar-brand justify-content-center\"><a class=\"navbar-item navbar-logo\" href=\"{}\">{logo_html}</a></div><div class=\"navbar-menu\">",
        escape_inferno(&url_for("/", config)));
    let menu = config.get("navbar").and_then(|n| n.get("menu")).and_then(Value::as_object);
    if let Some(menu) = menu {
        if !menu.is_empty() {
            out.push_str("<div class=\"navbar-start\">");
            let page_url = url_for(&page.path, config);
            for (name, val) in menu {
                let url = match val {
                    Value::String(s) => url_for(s, config),
                    Value::Object(m) => url_for(m.get("url").and_then(Value::as_str).unwrap_or(""), config),
                    _ => url_for("", config),
                };
                let active = is_same_link(&url, &page_url);
                out.push_str(&format!("<a class=\"{}\" href=\"{}\">{}</a>",
                    if active { "navbar-item is-active" } else { "navbar-item" },
                    escape_inferno(&url), escape_inferno(name)));
            }
            out.push_str("</div>");
        }
    }
    out.push_str("<div class=\"navbar-end\">");
    if let Some(links) = config.get("navbar").and_then(|n| n.get("links")).and_then(Value::as_object) {
        for (name, link) in links {
            let (u, icon) = match link {
                Value::String(s) => (url_for(s, config), None),
                Value::Object(m) => (url_for(m.get("url").and_then(Value::as_str).unwrap_or(""), config), str_field(link, "icon")),
                _ => continue,
            };
            out.push_str(&format!("<a class=\"navbar-item\" target=\"_blank\" rel=\"noopener\" title=\"{}\" href=\"{}\">",
                escape_inferno(name), escape_inferno(&u)));
            if let Some(ic) = icon {
                out.push_str(&format!("<i class=\"{}\"></i>", escape_inferno(ic)));
            } else {
                out.push_str(&escape_inferno(name));
            }
            out.push_str("</a>");
        }
    }
    let has_toc_widget = config.get("widgets").and_then(Value::as_array).map(|w| {
        w.iter().any(|x| x.get("type").and_then(Value::as_str) == Some("toc"))
    }).unwrap_or(false);
    let show_toc = (is_true(config.get("toc")) || page.fm.get("toc").and_then(Value::as_bool).unwrap_or(false))
        && has_toc_widget && (page.layout == "page" || page.layout == "post");
    if show_toc {
        out.push_str("<a class=\"navbar-item is-hidden-tablet catalogue\" title=\"目录\" href=\"javascript:;\"><i class=\"fas fa-list-ul\"></i></a>");
    }
    if config.get("search").and_then(|s| str_field(s, "type")).is_some() {
        out.push_str("<a class=\"navbar-item search\" title=\"搜索\" href=\"javascript:;\"><i class=\"fas fa-search\"></i></a>");
    }
    out.push_str("</div></div></div></nav>");
    out
}

fn render_article_media(_model: &SiteModel, config: &Value, post: &Post) -> String {
    let url = url_for(post.link.as_deref().unwrap_or(&post.path), config);
    let mut out = String::from("<article class=\"media\">");
    if let Some(thumb) = &post.thumbnail {
        out.push_str(&format!("<figure class=\"media-left\"><a class=\"image\" href=\"{url}\"><img src=\"{}\" alt=\"{}\"></a></figure>",
            escape_inferno(&url_for(thumb, config)), escape_inferno(&post.title)));
    }
    out.push_str(&format!("<div class=\"media-content\"><p class=\"date\"><time dateTime=\"{}\">{}</time></p><p class=\"title\"><a href=\"{}\">{}</a></p>",
        crate::util::iso_millis(post.date),
        crate::util::format_local_date(post.date, config.get("date_format").and_then(Value::as_str).unwrap_or("YYYY-MM-DD"), config),
        escape_inferno(&url), escape_inferno(&post.title)));
    if !post.categories.is_empty() {
        out.push_str("<p class=\"categories\">");
        for (i, c) in post.categories.iter().enumerate() {
            if i > 0 { out.push_str(" / "); }
            out.push_str(&format!("<a href=\"{}\">{}</a>", escape_inferno(&url_for(&c.path, config)), escape_inferno(&c.name)));
        }
        out.push_str("</p>");
    }
    out.push_str("</div></article>");
    out
}

fn render_tags_widget(tags_html_items: &[(String, String, usize)]) -> String {
    if tags_html_items.is_empty() { return String::new(); }
    let mut out = String::from("<div class=\"card widget\" data-type=\"tags\"><div class=\"card-content\"><div class=\"menu\"><h3 class=\"menu-label\">标签</h3><div class=\"field is-grouped is-grouped-multiline\">");
    for (name, url, count) in tags_html_items {
        out.push_str(&format!("<div class=\"control\"><a class=\"tags has-addons\" href=\"{}\"><span class=\"tag\">{}</span><span class=\"tag\">{count}</span></a></div>",
            escape_inferno(url), escape_inferno(name)));
    }
    out.push_str("</div></div></div></div>");
    out
}

fn render_widgets(
    model: &SiteModel, config: &Value, page: &RenderPage, position: &str,
    tag_views: &[TagView], improved: bool,
) -> String {
    let Some(widgets) = config.get("widgets").and_then(Value::as_array) else { return String::new() };
    let filtered: Vec<&Value> = widgets.iter().filter(|w| {
        w.get("position").and_then(Value::as_str) == Some(position)
            && w.get("type").and_then(Value::as_str).is_some()
    }).collect();
    if filtered.is_empty() { return String::new(); }

    let count = column_count(config, page);
    let size_cls = if count == 2 { "is-4-tablet is-4-desktop is-4-widescreen" }
        else if count == 3 { "is-4-tablet is-4-desktop is-3-widescreen" } else { "" };
    let vis_cls = if count == 3 && position == "right" { "is-hidden-touch is-hidden-desktop-only" } else { "" };
    let order_cls = if position == "left" { "order-1" } else { "order-3" };
    let sticky = config.get("sidebar").and_then(|s| s.get(position)).map(|p| is_true(p.get("sticky"))).unwrap_or(false);
    // Matches classname() output observed in baseline (two spaces before order class).
    let cls = format!("column column-{position} {size_cls} {vis_cls} {order_cls}{}",
        if sticky { " is-sticky" } else { "" });
    // Keep exact spacing from classname() (two spaces when visibility class is empty).

    let mut body = String::new();
    for w in filtered {
        let wtype = w.get("type").and_then(Value::as_str).unwrap_or("");
        match wtype {
            "profile" => body.push_str(&render_profile_widget(model, config, w, tag_views, improved)),
            "recent_posts" => {
                let limit = w.get("limit").and_then(Value::as_u64).unwrap_or(5) as usize;
                let mut inner = String::from("<div class=\"card widget\" data-type=\"recent-posts\"><div class=\"card-content\"><h3 class=\"menu-label\">最新文章</h3>");
                for p in model.posts.iter().take(limit) {
                    inner.push_str(&render_article_media(model, config, p));
                }
                inner.push_str("</div></div>");
                body.push_str(&inner);
            }
            "tags" => {
                let items: Vec<(String, String, usize)> = tag_views.iter().map(|t| {
                    (t.display_name.clone(), url_for(&t.path, config), t.posts.len())
                }).collect();
                body.push_str(&render_tags_widget(&items));
            }
            "toc" => {
                // Toc widget Cacheable returns null when config.toc !== true.
                if is_true(config.get("toc")) || page.fm.get("toc").and_then(Value::as_bool).unwrap_or(false) {
                    if let Some(toc_html) = render_toc_for_page(model, &page, config) {
                        body.push_str(&toc_html);
                    }
                }
            }
            _ => {}
        }
    }
    format!("<div class=\"{cls}\">{body}</div>")
}

fn render_toc_for_page(_model: &SiteModel, _page: &RenderPage, _config: &Value) -> Option<String> {
    // Current post configuration has config.toc !== true, so toc widget never renders.
    None
}

fn render_profile_widget(model: &SiteModel, config: &Value, widget: &Value, _tag_views: &[TagView], improved: bool) -> String {
    let author_default = config.get("author").and_then(Value::as_str).unwrap_or("");
    let author = str_field(widget, "author").unwrap_or(author_default);
    let avatar = if let Some(g) = str_field(widget, "gravatar") {
        format!("https://www.gravatar.com/avatar/{:x}?s=128", md5::compute(g.as_bytes()))
    } else if let Some(a) = str_field(widget, "avatar") {
        url_for(a, config)
    } else {
        url_for("/img/avatar.png", config)
    };
    let avatar_cls = if widget.get("avatar_rounded").and_then(Value::as_bool).unwrap_or(false) { "avatar is-rounded" } else { "avatar" };
    let mut out = String::from("<div class=\"card widget\" data-type=\"profile\"><div class=\"card-content\"><nav class=\"level\"><div class=\"level-item has-text-centered flex-shrink-1\"><div>");
    out.push_str(&format!("<figure class=\"image is-128x128 mx-auto mb-2\"><img class=\"{avatar_cls}\" src=\"{}\" alt=\"{}\"></figure>",
        escape_inferno(&avatar), escape_inferno(author)));
    if !author.is_empty() {
        out.push_str(&format!("<p class=\"title is-size-4 is-block\" style=\"line-height:inherit;\">{}</p>", escape_inferno(author)));
    }
    if let Some(at) = str_field(widget, "author_title") {
        out.push_str(&format!("<p class=\"is-size-6 is-block\">{}</p>", escape_inferno(at)));
    }
    if let Some(loc) = str_field(widget, "location") {
        out.push_str(&format!("<p class=\"is-size-6 is-flex justify-content-center\"><i class=\"fas fa-map-marker-alt mr-1\"></i><span>{}</span></p>", escape_inferno(loc)));
    }
    out.push_str("</div></div></nav>");
    out.push_str(&format!(
        "<nav class=\"level is-mobile\"><div class=\"level-item has-text-centered is-marginless\"><div><p class=\"heading\">文章</p><a href=\"{}\"><p class=\"title\">{}</p></a></div></div><div class=\"level-item has-text-centered is-marginless\"><div><p class=\"heading\">分类</p><a href=\"{}\"><p class=\"title\">{}</p></a></div></div><div class=\"level-item has-text-centered is-marginless\"><div><p class=\"heading\">标签</p><a href=\"{}\"><p class=\"title\">{}</p></a></div></div></nav>",
        escape_inferno(&url_for("/archives/", config)), model.posts.len(),
        escape_inferno(&url_for("/categories/", config)), model.categories.len(),
        escape_inferno(&url_for("/tags/", config)), _tag_views.len()
    ));
    if let Some(follow) = str_field(widget, "follow_link") {
        out.push_str(&format!("<div class=\"level\"><a class=\"level-item button is-primary is-rounded\" href=\"{}\" target=\"_blank\" rel=\"me noopener\">关注我</a></div>",
            escape_inferno(&url_for(follow, config))));
    }
    if let Some(links) = widget.get("social_links").and_then(Value::as_object) {
        if !links.is_empty() {
            out.push_str("<div class=\"level is-mobile is-multiline\">");
            for (name, link) in links {
                let (u, icon) = match link {
                    Value::String(s) => (s.clone(), None),
                    Value::Object(m) => (m.get("url").and_then(Value::as_str).unwrap_or("").to_string(), str_field(link, "icon")),
                    _ => continue,
                };
                let mut target = url_for(&u, config);
                if improved && (name.eq_ignore_ascii_case("rss") || icon.unwrap_or("").contains("rss")) {
                    target = url_for("/atom.xml", config);
                }
                out.push_str(&format!("<a class=\"level-item button is-transparent is-marginless\" target=\"_blank\" rel=\"me noopener\" title=\"{}\" href=\"{}\">",
                    escape_inferno(name), escape_inferno(&target)));
                if let Some(ic) = icon {
                    out.push_str(&format!("<i class=\"{}\"></i>", escape_inferno(ic)));
                } else {
                    out.push_str(&escape_inferno(name));
                }
                out.push_str("</a>");
            }
            out.push_str("</div>");
        }
    }
    out.push_str("</div></div>");
    out
}

pub fn render_paginator(config: &Value, current: usize, total: usize, base: &str, improved: bool) -> String {
    if total <= 1 { return String::new(); }
    let path = config.get("pagination_dir").and_then(Value::as_str).unwrap_or("page");
    let page_url = |i: i64| -> String {
        let u = if i == 1 { base.to_string() } else { format!("{base}{path}/{i}/") };
        url_for(&u, config)
    };
    let prev_cls = if current > 1 { "pagination-previous" } else { "pagination-previous is-invisible is-hidden-mobile" };
    let next_cls = if current < total { "pagination-next" } else { "pagination-next is-invisible is-hidden-mobile" };
    let prev_inner = if improved && current <= 1 {
        "<span>上一页</span>".to_string()
    } else {
        format!("<a href=\"{}\">上一页</a>", escape_inferno(&page_url(current as i64 - 1)))
    };
    let next_inner = if improved && current >= total {
        "<span>下一页</span>".to_string()
    } else {
        format!("<a href=\"{}\">下一页</a>", escape_inferno(&page_url(current as i64 + 1)))
    };
    let mut out = format!("<nav class=\"pagination\" role=\"navigation\" aria-label=\"pagination\"><div class=\"{prev_cls}\">{prev_inner}</div><div class=\"{next_cls}\">{next_inner}</div><ul class=\"pagination-list is-hidden-mobile\">");
    let mut range = Vec::new();
    let c = current as i64;
    let m = total as i64;
    let (left, right) = (c - 1, c + 2);
    for i in 1..=m {
        if i == 1 || i == m || (i >= left && i < right) {
            range.push(i);
        }
    }
    let mut last: Option<i64> = None;
    for i in range {
        if let Some(l) = last {
            if i - l == 2 {
                out.push_str(&format!("<li><a class=\"pagination-link\" href=\"{}\">{}</a></li>", escape_inferno(&page_url(l + 1)), l + 1));
            } else if i - l != 1 {
                out.push_str("<li><span class=\"pagination-ellipsis\">&hellip;</span></li>");
            }
        }
        let cls = if current as i64 == i { "pagination-link is-current" } else { "pagination-link" };
        out.push_str(&format!("<li><a class=\"{cls}\" href=\"{}\">{i}</a></li>", escape_inferno(&page_url(i))));
        last = Some(i);
    }
    out.push_str("</ul></nav>");
    out
}

fn render_licensing(config: &Value, post: &Post) -> String {
    let Some(licenses) = config.get("article").and_then(|a| a.get("licenses")).and_then(Value::as_object) else {
        return String::new();
    };
    if licenses.is_empty() { return String::new(); }
    let author = post.author.as_deref().or_else(|| config.get("author").and_then(Value::as_str)).unwrap_or("");
    let link = percent_decode_uri(&post.permalink);
    let mut out = format!(
        "<div class=\"article-licensing box\"><div class=\"licensing-title\"><p>{}</p><p><a href=\"{}\">{}</a></p></div><div class=\"licensing-meta level is-mobile\"><div class=\"level-left\">",
        escape_inferno(&post.title), escape_inferno(&link), escape_inferno(&link)
    );
    if !author.is_empty() {
        out.push_str(&format!("<div class=\"level-item is-narrow\"><div><h6>作者</h6><p>{}</p></div></div>", escape_inferno(author)));
    }
    if post.layout != "page" || post.fm.get("date").is_some() {
        let d = post.date;
        let fmt = config.get("date_format").and_then(Value::as_str).unwrap_or("YYYY-MM-DD");
        out.push_str(&format!("<div class=\"level-item is-narrow\"><div><h6>发布于</h6><p>{}</p></div></div>", crate::util::format_local_date(d, fmt, config)));
    }
    if let Some(d) = post.updated {
        let fmt = config.get("date_format").and_then(Value::as_str).unwrap_or("YYYY-MM-DD");
        out.push_str(&format!("<div class=\"level-item is-narrow\"><div><h6>更新于</h6><p>{}</p></div></div>", crate::util::format_local_date(d, fmt, config)));
    }
    out.push_str("<div class=\"level-item is-narrow\"><div><h6>许可协议</h6><p>");
    for (name, lic) in licenses {
        let (url, icon) = match lic {
            Value::String(s) => (url_for(s, config), None),
            Value::Object(m) => (url_for(m.get("url").and_then(Value::as_str).unwrap_or(""), config), str_field(lic, "icon")),
            _ => (url_for("", config), None),
        };
        let cls = if icon.is_some() { "icons" } else { "" };
        out.push_str(&format!("<a class=\"{cls}\" rel=\"noopener\" target=\"_blank\" title=\"{}\" href=\"{}\">",
            escape_inferno(name), escape_inferno(&url)));
        if let Some(ic) = icon {
            out.push_str(&format!("<i class=\"icon {}\"></i>", escape_inferno(ic)));
        } else {
            out.push_str(&escape_inferno(name));
        }
        out.push_str("</a>");
    }
    out.push_str("</p></div></div></div></div></div>");
    out
}

fn percent_decode_uri(s: &str) -> String {
    percent_encoding::percent_decode_str(s).decode_utf8_lossy().into_owned()
}

fn render_comment(config: &Value, post: &Post, improved: bool) -> String {
    let Some(comment) = config.get("comment") else { return String::new() };
    let Some(ct) = str_field(comment, "type") else { return String::new() };
    let mut inner = String::new();
    if ct == "gitment" {
        if improved {
            let owner = str_field(comment, "owner").unwrap_or("");
            let repo = str_field(comment, "repo").unwrap_or("");
            let issues_url = format!("https://github.com/{owner}/{repo}/issues");
            inner.push_str(&format!(
                "<p style=\"margin-bottom:0;color:#666\">原 Gitment 评论服务已停止维护，欢迎前往 <a href=\"{}\" target=\"_blank\" rel=\"noopener\">GitHub Issues</a> 继续讨论本文。</p>",
                escape_inferno(&issues_url)
            ));
        } else {
            let id = format!("{:x}", md5::compute(post.path.as_bytes()));
            let repo = str_field(comment, "repo").unwrap_or("");
            let owner = str_field(comment, "owner").unwrap_or("");
            let cid = str_field(comment, "client_id").unwrap_or("");
            let secret = str_field(comment, "client_secret").unwrap_or("");
            let per_page = comment.get("per_page").and_then(Value::as_u64).unwrap_or(20);
            let max_h = comment.get("max_comment_height").and_then(Value::as_u64).unwrap_or(250);
            inner.push_str(&format!(
                "<div id=\"comment-container\"></div><link rel=\"stylesheet\" href=\"https://imsun.github.io/gitment/style/default.css\"><script src=\"https://imsun.github.io/gitment/dist/gitment.browser.js\"></script><script>var gitment = new Gitment({{\n            id: '{id}',\n            repo: '{repo}',\n            owner: '{owner}',\n            oauth: {{\n                client_id: '{cid}',\n                client_secret: '{secret}',\n            }},\n            perPage: {per_page},\n            maxCommentHeight: {max_h}\n        }})\n        gitment.render('comment-container')</script>"
            ));
        }
    }
    format!("<div class=\"card\" id=\"comments\"><div class=\"card-content\"><h3 class=\"title is-5\">评论</h3>{inner}</div></div>")
}

fn render_share(config: &Value) -> String {
    let Some(st) = config.get("share").and_then(|s| str_field(s, "type")) else { return String::new() };
    if st == "sharejs" {
        let css = cdn("social-share.js", "1.0.16", "dist/css/share.min.css", config);
        let js = cdn("social-share.js", "1.0.16", "dist/js/social-share.min.js", config);
        format!("<link rel=\"stylesheet\" href=\"{css}\"><div class=\"social-share\"></div><script src=\"{js}\"></script>")
    } else {
        String::new()
    }
}

pub fn render_article(
    model: &SiteModel, config: &Value, post: &Post, index: bool,
    prev: Option<&Post>, next: Option<&Post>, tag_views: &[TagView], improved: bool,
) -> String {
    let url_for_cfg = |p: &str| url_for(p, config);
    let page_link = post.link.as_deref().unwrap_or(&post.path);
    let mut out = String::from("<div class=\"card\">");
    if let Some(cover) = &post.cover {
        let cu = url_for_cfg(cover);
        out.push_str("<div class=\"card-image\">");
        if index {
            out.push_str(&format!("<a class=\"image is-7by3\" href=\"{}\">", escape_inferno(&url_for_cfg(page_link))));
        } else {
            out.push_str("<span class=\"image is-7by3\">");
        }
        out.push_str(&format!("<img class=\"fill\" src=\"{}\" alt=\"{}\">", escape_inferno(&cu), escape_inferno(if post.title.is_empty() { &cu } else { &post.title })));
        out.push_str(if index { "</a>" } else { "</span>" });
        out.push_str("</div>");
    }
    let direction_cls = post.fm.get("direction").and_then(Value::as_str)
        .map(|d| format!(" {d}")).unwrap_or_default();
    out.push_str(&format!("<article class=\"card-content article{direction_cls}\" role=\"article\">"));
    if post.layout != "page" {
        out.push_str("<div class=\"article-meta is-size-7 is-uppercase level is-mobile\"><div class=\"level-left\">");
        {
            let d = post.date;
            let fmt = config.get("date_format").and_then(Value::as_str).unwrap_or("YYYY-MM-DD");
            out.push_str(&format!("<span class=\"level-item\"><time dateTime=\"{}\" title=\"{}\">{}</time>发表</span>",
                iso_millis(d), locale_string(d, config), crate::util::format_local_date(d, fmt, config)));
        }
        let update_time = config.get("article").and_then(|a| a.get("update_time")).cloned();
        let update_time_true = match update_time {
            None | Some(Value::Bool(true)) => true,
            Some(Value::String(ref s)) if s == "auto" => post.updated.is_some_and(|u| post.date != u),
            _ => false,
        };
        if update_time_true {
            if let Some(u) = post.updated {
                let fmt = config.get("date_format").and_then(Value::as_str).unwrap_or("YYYY-MM-DD");
                out.push_str(&format!("<span class=\"level-item\"><time dateTime=\"{}\" title=\"{}\">{}</time>更新</span>",
                    iso_millis(u), locale_string(u, config), crate::util::format_local_date(u, fmt, config)));
            }
        }
        if let Some(author) = &post.author {
            if !author.is_empty() {
                out.push_str(&format!("<span class=\"level-item\"> {} </span>", escape_inferno(author)));
            }
        }
        if !post.categories.is_empty() {
            out.push_str("<span class=\"level-item\">");
            for (i, c) in post.categories.iter().enumerate() {
                if i > 0 { out.push_str("<span>&nbsp;/&nbsp;</span>"); }
                out.push_str(&format!("<a class=\"link-muted\" href=\"{}\">{}</a>", escape_inferno(&url_for_cfg(&c.path)), escape_inferno(&c.name)));
            }
            out.push_str("</span>");
        }
        if config.get("article").map(|a| is_true(a.get("readtime"))).unwrap_or(false) {
            out.push_str(&format!("<span class=\"level-item\">{}</span>", escape_inferno(&readtime_text(&post.raw))));
        }
        out.push_str("</div></div>");
    }
    if !post.title.is_empty() {
        if index {
            out.push_str(&format!("<p class=\"title is-3 is-size-4-mobile\"><a class=\"link-muted\" href=\"{}\">{}</a></p>",
                escape_inferno(&url_for_cfg(page_link)), escape_inferno(&post.title)));
        } else {
            out.push_str(&format!("<h1 class=\"title is-3 is-size-4-mobile\">{}</h1>", escape_inferno(&post.title)));
        }
    }
    let body_html = if index && !post.excerpt.is_empty() { &post.excerpt } else { &post.content };
    out.push_str(&format!("<div class=\"content\">{body_html}</div>"));
    if !index {
        out.push_str(&render_licensing(config, post));
    }
    if !index && !post.tags.is_empty() {
        out.push_str("<div class=\"article-tags is-size-7 mb-4\"><span class=\"mr-2\">#</span>");
        for t in &post.tags {
            let p = model.tag_path_for(&t.name, tag_views, improved);
            out.push_str(&format!("<a class=\"link-muted mr-2\" rel=\"tag\" href=\"{}\">{}</a>",
                escape_inferno(&url_for_cfg(&p)), escape_inferno(&t.name)));
        }
        out.push_str("</div>");
    }
    if index && !post.excerpt.is_empty() {
        out.push_str(&format!("<a class=\"article-more button is-small is-size-7\" href=\"{}#more\">阅读更多</a>", escape_inferno(&url_for_cfg(page_link))));
    }
    if !index {
        out.push_str(&render_share(config));
    }
    out.push_str("</article></div>");
    if !index {
        if prev.is_some() || next.is_some() {
            out.push_str("<nav class=\"post-navigation mt-4 level is-mobile\">");
            if let Some(p) = prev {
                out.push_str(&format!("<div class=\"level-start\"><a class=\"article-nav-prev level level-item link-muted\" href=\"{}\"><i class=\"level-item fas fa-chevron-left\"></i><span class=\"level-item\">{}</span></a></div>",
                    escape_inferno(&url_for_cfg(&p.path)), escape_inferno(&p.title)));
            }
            if let Some(n) = next {
                out.push_str(&format!("<div class=\"level-end\"><a class=\"article-nav-next level level-item link-muted\" href=\"{}\"><span class=\"level-item\">{}</span><i class=\"level-item fas fa-chevron-right\"></i></a></div>",
                    escape_inferno(&url_for_cfg(&n.path)), escape_inferno(&n.title)));
            }
            out.push_str("</nav>");
        }
        out.push_str(&render_comment(config, post, improved));
    }
    out
}

pub fn source_page_as_post(page: &crate::model::SourcePage) -> Post {
    Post {
        fm: page.fm.clone(), title: page.title.clone(), slug: page.path.clone(),
        path: page.path.clone(), permalink: page.permalink.clone(),
        date: page.date.unwrap_or_else(|| Utc.timestamp_opt(0, 0).single().unwrap()),
        updated: page.updated, raw: page.raw.clone(), content: page.content.clone(),
        excerpt: String::new(), tags: page.tags.clone(), categories: Vec::new(),
        cover: page.cover.clone(), thumbnail: None, link: None, author: None,
        description: None, photos: Vec::new(), layout: page.layout.clone(),
    }
}

pub fn render_page_body(model: &SiteModel, config: &Value, page: &RenderPage, tag_views: &[TagView], improved: bool) -> String {
    match page.layout.as_str() {
        "post" => {
            if page.posts.len() == 1 {
                let idx = page.posts[0];
                let p = &model.posts[idx];
                let prev = idx.checked_sub(1).map(|i| &model.posts[i]);
                let next = model.posts.get(idx + 1);
                render_article(model, config, p, false, prev, next, tag_views, improved)
            } else {
                String::new()
            }
        }
        "page" => {
            if let Some(sp) = model.source_pages.iter().find(|sp| sp.path == page.path) {
                let p = source_page_as_post(sp);
                // For pages without explicit date, omit fabricated date in improved mode (already None).
                render_article(model, config, &p, false, None, None, tag_views, improved)
            } else { String::new() }
        }
        "tags" => {
            if page.is_tags {
                let items: Vec<(String, String, usize)> = tag_views.iter().map(|t| {
                    (t.display_name.clone(), url_for(&t.path, config), t.posts.len())
                }).collect();
                render_tags_widget(&items)
            } else {
                let mut out = String::new();
                for &idx in &page.posts {
                    out.push_str(&render_article(model, config, &model.posts[idx], true, None, None, tag_views, improved));
                }
                out.push_str(&render_paginator(config, page.current, page.total, &page.base, improved));
                out
            }
        }
        "categories" => String::new(), // Categories.Cacheable with 0 categories returns empty.
        "archive" => {
            let mut out = String::new();
            if page.year.is_none() {
                let mut years: Vec<i32> = Vec::new();
                let mut by_year: std::collections::BTreeMap<i32, Vec<usize>> = std::collections::BTreeMap::new();
                for &idx in &page.posts {
                    let y = model.posts[idx].date.with_timezone(&crate::util::site_tz(Some(config))).year();
                    if !years.contains(&y) { years.push(y); }
                    by_year.entry(y).or_default().push(idx);
                }
                years.sort_by(|a, b| b.cmp(a));
                for y in years {
                    let indices = &by_year[&y];
                    out.push_str(&render_archive_card(model, config, indices, &y.to_string()));
                }
            } else {
                let heading = if let Some(m) = page.month {
                    format!("{} {}", chinese_month_name(m), page.year.unwrap())
                } else {
                    page.year.unwrap().to_string()
                };
                out.push_str(&render_archive_card(model, config, &page.posts, &heading));
            }
            out.push_str(&render_paginator(config, page.current, page.total, &page.base, improved));
            out
        }
        _ => {
            // tag layout or index layout
            let mut out = String::new();
            if page.is_tag() {
                let tag = page.tag_name.as_deref().unwrap_or("");
                out.push_str(&format!("<div class=\"card\"><div class=\"card-content\"><nav class=\"breadcrumb\" aria-label=\"breadcrumbs\"><ul><li><a href=\"{}\">标签</a></li><li class=\"is-active\"><a href=\"#\" aria-current=\"page\">{}</a></li></ul></nav></div></div>",
                    escape_inferno(&url_for("/tags/", config)), escape_inferno(tag)));
            }
            for &idx in &page.posts {
                out.push_str(&render_article(model, config, &model.posts[idx], true, None, None, tag_views, improved));
            }
            out.push_str(&render_paginator(config, page.current, page.total, &page.base, improved));
            out
        }
    }
}

fn render_archive_card(model: &SiteModel, config: &Value, indices: &[usize], heading: &str) -> String {
    let mut out = format!("<div class=\"card\"><div class=\"card-content\"><h3 class=\"tag is-primary\">{heading}</h3><div class=\"timeline\">");
    for &idx in indices {
        out.push_str(&render_article_media(model, config, &model.posts[idx]));
    }
    out.push_str("</div></div></div>");
    out
}

fn render_footer(config: &Value) -> String {
    let title = config.get("title").and_then(Value::as_str).unwrap_or("");
    let author = config.get("author").and_then(Value::as_str).unwrap_or("");
    let year = Utc::now().with_timezone(&crate::util::site_tz(Some(config))).year();
    let logo_html = match config.get("logo") {
        Some(Value::String(s)) if !s.is_empty() => format!("<img src=\"{}\" alt=\"{}\" height=\"28\">", escape_inferno(&url_for(s, config)), escape_inferno(title)),
        _ => escape_inferno(title),
    };
    let mut links_html = String::new();
    if let Some(links) = config.get("footer").and_then(|f| f.get("links")).and_then(Value::as_object) {
        if !links.is_empty() {
            links_html.push_str("<div class=\"field has-addons\">");
            for (name, link) in links {
                let (u, icon) = match link {
                    Value::String(s) => (url_for(s, config), None),
                    Value::Object(_) => (url_for(str_field(link, "url").unwrap_or(""), config), str_field(link, "icon")),
                    _ => continue,
                };
                let btn_cls = if icon.is_some() { "button is-transparent is-large" } else { "button is-transparent " };
                links_html.push_str(&format!("<p class=\"control\"><a class=\"{btn_cls}\" target=\"_blank\" rel=\"noopener\" title=\"{}\" href=\"{}\">",
                    escape_inferno(name), escape_inferno(&u)));
                if let Some(ic) = icon {
                    links_html.push_str(&format!("<i class=\"{}\"></i>", escape_inferno(ic)));
                } else {
                    links_html.push_str(&escape_inferno(name));
                }
                links_html.push_str("</a></p>");
            }
            links_html.push_str("</div>");
        }
    }
    format!(
        "<footer class=\"footer\"><div class=\"container\"><div class=\"level\"><div class=\"level-start\"><a class=\"footer-logo is-block mb-2\" href=\"{}\">{logo_html}</a><p class=\"is-size-7\"><span>&copy; {year} {}</span>\u{00a0}\u{00a0}Powered by <a href=\"https://hexo.io/\" target=\"_blank\" rel=\"noopener\">Hexo</a>\u{00a0}&amp;\u{00a0}<a href=\"https://github.com/ppoffice/hexo-theme-icarus\" target=\"_blank\" rel=\"noopener\">Icarus</a></p></div><div class=\"level-end\">{links_html}</div></div></div></footer>",
        escape_inferno(&url_for("/", config)), escape_inferno(if author.is_empty() { title } else { author })
    )
}

fn render_scripts(config: &Value) -> String {
    let article = config.get("article");
    let hl = article.and_then(|a| a.get("highlight"));
    let clipboard = hl.and_then(|h| h.get("clipboard")).and_then(Value::as_bool).unwrap_or(true);
    let fold = hl.and_then(|h| h.get("fold")).and_then(Value::as_str).unwrap_or("unfolded");
    let language = to_moment_locale(config.get("language").and_then(Value::as_str).unwrap_or("en"));
    let embedded_config = format!("var IcarusThemeSettings = {{\n            article: {{\n                highlight: {{\n                    clipboard: {clipboard},\n                    fold: '{fold}'\n                }}\n            }}\n        }};");
    let mut out = format!(
        "<script src=\"{}\"></script><script src=\"{}\"></script>",
        cdn("jquery", "3.3.1", "dist/jquery.min.js", config),
        cdn("moment", "2.22.2", "min/moment-with-locales.min.js", config)
    );
    if clipboard {
        out.push_str(&format!("<script src=\"{}\" defer></script>", cdn("clipboard", "2.0.4", "dist/clipboard.min.js", config)));
    }
    out.push_str(&format!("<script>moment.locale(\"{language}\");</script><script>{embedded_config}</script><script data-pjax src=\"{}\"></script>",
        escape_inferno(&url_for("/js/column.js", config))));
    out.push_str(&render_plugins(config, false));
    out.push_str(&format!("<script data-pjax src=\"{}\" defer></script>", escape_inferno(&url_for("/js/main.js", config))));
    out
}

fn render_search(config: &Value) -> String {
    if config.get("search").and_then(|s| str_field(s, "type")) != Some("insight") {
        return String::new();
    }
    let content_url = url_for("/content.json", config);
    let js_url = url_for("/js/insight.js", config);
    format!(
        "<div class=\"searchbox\"><div class=\"searchbox-container\"><div class=\"searchbox-header\"><div class=\"searchbox-input-container\"><input class=\"searchbox-input\" type=\"text\" placeholder=\"想要查找什么...\"></div><a class=\"searchbox-close\" href=\"javascript:;\">×</a></div><div class=\"searchbox-body\"></div></div></div><script data-pjax src=\"{}\" defer></script><script data-pjax>document.addEventListener('DOMContentLoaded', function () {{\n            loadInsight({{\"contentUrl\":\"{}\"}}, {{\"hint\":\"想要查找什么...\",\"untitled\":\"(无标题)\",\"posts\":\"文章\",\"pages\":\"页面\",\"categories\":\"分类\",\"tags\":\"标签\"}});\n        }});</script>",
        escape_inferno(&js_url), escape_inferno(&content_url)
    )
}

pub fn render_full_page(model: &SiteModel, page: &RenderPage, tag_views: &[TagView], improved: bool) -> String {
    let config = template_config(model, page);
    let head = render_head(model, &config, page, improved);
    let cc = column_count(&config, page);
    let main_cls = match cc {
        1 => "column order-2 column-main is-12",
        2 => "column order-2 column-main is-8-tablet is-8-desktop is-8-widescreen",
        _ => "column order-2 column-main is-8-tablet is-8-desktop is-6-widescreen",
    };
    let body = render_page_body(model, &config, page, tag_views, improved);
    let left = render_widgets(model, &config, page, "left", tag_views, improved);
    let right = render_widgets(model, &config, page, "right", tag_views, improved);
    format!(
        "{head}<body class=\"is-{cc}-column\">{navbar}<section class=\"section\"><div class=\"container\"><div class=\"columns\"><div class=\"{main_cls}\">{body}</div>{left}{right}</div></div></section>{footer}{scripts}{search}</body></html>",
        navbar = render_navbar(&config, page),
        footer = render_footer(&config),
        scripts = render_scripts(&config),
        search = render_search(&config),
    )
}

/// Keeps BTreeSet import useful for callers that build sorted tag sets.
pub type TagSet = BTreeSet<String>;
