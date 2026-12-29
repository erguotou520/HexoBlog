use anyhow::Result;
use hexo_rs::filters::{apply_external_links, extract_excerpt};
use hexo_rs::markdown::MarkdownEngine;
use serde_json::Value;

fn main() -> Result<()> {
    let path = std::env::args().nth(1).unwrap_or_else(|| "/tmp/hexo-locals.json".into());
    if !std::path::Path::new(&path).exists() {
        eprintln!("Snapshot {path} not found. Generate it first with:\n  node hexo-rs/scripts/export_hexo_locals.cjs {path}");
        std::process::exit(2);
    }
    let data: Value = serde_json::from_str(&std::fs::read_to_string(&path)?)?;
    let engine = MarkdownEngine::new()?;
    let cfg = serde_json::json!({
        "markdownRender": {"html": true, "xhtmlOut": false, "breaks": true, "linkify": true, "typographer": true, "quotes": "“”‘’"},
        "markdownPlugins": ["markdown-it-footnote", "markdown-it-sup", "markdown-it-sub", "markdown-it-abbr", "markdown-it-emoji"],
        "anchors": {"level": 2, "collisionSuffix": "v", "permalink": false, "permalinkClass": "header-anchor"},
        "highlight": {"enable": true, "line_number": true, "auto_detect": false}
    });
    let mut ok_full = 0;
    let mut ok_ex = 0;
    let posts = data["posts"].as_array().unwrap();
    for p in posts {
        let raw = p["raw"].as_str().unwrap();
        let rendered = engine.render(raw, &cfg)?;
        let site = "https://blog.erguotou.me";
        let linked = apply_external_links(&rendered, site, &[]);
        let (full, ex, _) = extract_excerpt(&linked, None);
        let expected_full = p["content"].as_str().unwrap_or("");
        let expected_ex = p["excerpt"].as_str().unwrap_or("");
        if full == expected_full { ok_full += 1; } else {
            let byte_pos = full.bytes().zip(expected_full.bytes()).position(|(a,b)| a!=b).unwrap_or(0);
            let char_pos = full[..byte_pos.min(full.len())].chars().count();
            let ours: String = full.chars().skip(char_pos).take(180).collect();
            let exp: String = expected_full.chars().skip(char_pos).take(180).collect();
            println!("FULL DIFF {} at {}:\n ours: {:?}\n hexo: {:?}", p["slug"], byte_pos, ours, exp);
        }
        if ex == expected_ex { ok_ex += 1; } else {
            let diff_at = ex.bytes().zip(expected_ex.bytes()).position(|(a,b)| a!=b).unwrap_or(0);
            println!("EX DIFF {} at {} (lens {} vs {})", p["slug"], diff_at, ex.len(), expected_ex.len());
        }
    }
    println!("full match: {}/{}, excerpt match: {}/{}", ok_full, posts.len(), ok_ex, posts.len());
    Ok(())
}
