//! Improved-mode post-processing that repairs broken internal links and misplaced
//! relative images emitted by legacy posts. Never runs in `--compat` mode.

use crate::model::SiteModel;
use crate::util::url_for;
use percent_encoding::percent_decode_str;
use regex::Regex;
use std::collections::HashMap;
use std::path::Path;
use walkdir::WalkDir;

pub struct LinkFixer {
    image_rel_by_basename: HashMap<String, String>,
    known_images: HashMap<String, String>,
    post_urls_by_key: HashMap<String, String>,
    bare_domain_re: Regex,
}

impl LinkFixer {
    pub fn new(model: &SiteModel, base_dir: &Path) -> Self {
        let base_config = model.base_config.clone();
        let mut image_rel_by_basename: HashMap<String, Option<String>> = HashMap::new();
        let mut known_images = HashMap::new();
        let source_dir = base_dir.join("source");
        for entry in WalkDir::new(&source_dir).sort_by_file_name().into_iter().flatten() {
            if !entry.file_type().is_file() { continue; }
            let Ok(rel) = entry.path().strip_prefix(&source_dir) else { continue };
            let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
            if parts.iter().any(|p| p.starts_with('_') || p.starts_with('.')) { continue; }
            let rel_str = parts.join("/");
            let ext_ok = entry.path().extension().and_then(|s| s.to_str()).map(|e| {
                matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "ico" | "bmp")
            }).unwrap_or(false);
            if !ext_ok { continue; }
            let url = url_for(&format!("/{rel_str}"), &base_config);
            known_images.insert(rel_str.clone(), url.clone());
            if let Some(name) = parts.last() {
                let key = name.to_lowercase();
                image_rel_by_basename.entry(key).and_modify(|existing| {
                    if existing.as_deref() != Some(url.as_str()) { *existing = None; }
                }).or_insert(Some(url));
            }
        }
        let image_rel_by_basename = image_rel_by_basename.into_iter()
            .filter_map(|(k, v)| v.map(|u| (k, u))).collect();

        let mut post_urls_by_key = HashMap::new();
        for p in &model.posts {
            let root_rel = format!("/{}", p.path.trim_start_matches('/'));
            let u = url_for(&root_rel, &base_config);
            post_urls_by_key.insert(p.slug.clone(), u.clone());
            post_urls_by_key.insert(p.path.trim_end_matches("index.html").trim_end_matches('/').to_string(), u.clone());
            if let Some(stem) = p.path.strip_suffix(".html") {
                post_urls_by_key.insert(stem.to_string(), url_for(&format!("/{stem}.html"), &base_config));
            }
        }

        Self {
            image_rel_by_basename,
            known_images,
            post_urls_by_key,
            bare_domain_re: Regex::new(r"^(?:[a-zA-Z0-9-]+\.)+[a-zA-Z]{2,}(?:[/?#].*)?$").unwrap(),
        }
    }

    fn rewrite_img_src(&self, src: &str) -> Option<String> {
        let s = src.trim();
        if s.is_empty() || s.starts_with("http:") || s.starts_with("https:") || s.starts_with("//") || s.starts_with("data:") || s.starts_with("blob:") {
            return None;
        }
        let decoded = percent_decode_str(s).decode_utf8_lossy().into_owned();
        let trimmed = decoded.trim_start_matches('/');
        let clean = trimmed.strip_prefix("./").unwrap_or(trimmed);
        if let Some(u) = self.known_images.get(clean) {
            if u != src { return Some(u.clone()); }
            return None;
        }
        if let Some(name) = clean.rsplit('/').next() {
            if let Some(u) = self.image_rel_by_basename.get(&name.to_lowercase()) {
                return Some(u.clone());
            }
        }
        None
    }

    fn rewrite_href(&self, href: &str) -> Option<String> {
        let s = href.trim();
        if s.is_empty() || s.starts_with('#') || s.starts_with('/') || s.starts_with("//") {
            return None;
        }
        if let Some((scheme, _)) = s.split_once(':') {
            if scheme.chars().all(|c| c.is_ascii_alphabetic()) { return None; }
        }
        if looks_like_bare_domain(&self.bare_domain_re, s) {
            return Some(format!("https://{s}"));
        }
        let decoded = percent_decode_str(s).decode_utf8_lossy().into_owned();
        let clean = decoded.trim_start_matches("./").trim_end_matches('/');
        let clean_no_idx = clean.strip_suffix("index.html").unwrap_or(clean).trim_end_matches('/');
        if let Some(u) = self.post_urls_by_key.get(clean) {
            return Some(u.clone());
        }
        if let Some(u) = self.post_urls_by_key.get(clean_no_idx) {
            return Some(u.clone());
        }
        None
    }

    pub fn apply(&self, html: &str) -> String {
        let img_re = Regex::new(r#"<img\b[^>]*>"#).unwrap();
        let src_re = Regex::new(r#"src="([^"]*)""#).unwrap();
        let a_re = Regex::new(r#"<a\b[^>]*>"#).unwrap();
        let href_re = Regex::new(r#"href="([^"]*)""#).unwrap();

        let after_imgs = img_re.replace_all(html, |caps: &regex::Captures| {
            let tag = &caps[0];
            src_re.replace(tag, |c: &regex::Captures| -> String {
                self.rewrite_img_src(&c[1]).map(|u| format!("src=\"{u}\"")).unwrap_or_else(|| c[0].to_string())
            }).into_owned()
        });
        let after_links = a_re.replace_all(&after_imgs, |caps: &regex::Captures| {
            let tag = &caps[0];
            href_re.replace(tag, |c: &regex::Captures| -> String {
                self.rewrite_href(&c[1]).map(|h| format!("href=\"{h}\"")).unwrap_or_else(|| c[0].to_string())
            }).into_owned()
        });
        after_links.into_owned()
    }
}


fn looks_like_bare_domain(re: &Regex, s: &str) -> bool {
    let host_part = s.split(['/', '?', '#']).next().unwrap_or(s);
    let tld = host_part.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    let file_exts = ["md", "markdown", "html", "htm", "png", "jpg", "jpeg", "gif", "svg", "webp", "css", "js", "json", "xml", "txt", "pdf", "zip"];
    re.is_match(s) && !file_exts.contains(&tld.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bare_domain_detection_excludes_filenames() {
        let re = Regex::new(r"^(?:[a-zA-Z0-9-]+\.)+[a-zA-Z]{2,}(?:[/?#].*)?$").unwrap();
        assert!(looks_like_bare_domain(&re, "blog.erguotou.me"));
        assert!(looks_like_bare_domain(&re, "www.ahetyy.com/path"));
        assert!(!looks_like_bare_domain(&re, "my-page"));
        assert!(!looks_like_bare_domain(&re, "foo.md"));
        assert!(!looks_like_bare_domain(&re, "image.png"));
        assert!(!looks_like_bare_domain(&re, "my-jev-full-journey"));
    }
}
