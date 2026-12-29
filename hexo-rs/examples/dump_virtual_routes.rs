use anyhow::Result;
use hexo_rs::markdown::MarkdownEngine;
use hexo_rs::model::SiteModel;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Dumps hexo-rs's in-memory virtual HTML routes (before case-insensitive disk collision),
/// for exact logical-route comparison with `scripts/dump_official_routes.cjs`.
fn main() -> Result<()> {
    let out = std::env::args().nth(1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp/rust-virtual-routes.json"));
    let compat = std::env::args().any(|a| a == "--compat");
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf();
    let engine = MarkdownEngine::new()?;
    let model = SiteModel::load(&root, &engine)?;
    let files = hexo_rs::generator::build_virtual_files(&model, !compat, &root)?;
    let map: BTreeMap<String, String> = files.into_iter()
        .filter(|(k, _)| k.ends_with(".html"))
        .map(|(k, v)| (k, String::from_utf8(v).unwrap_or_default()))
        .collect();
    std::fs::write(&out, serde_json::to_vec(&map)?)?;
    println!("wrote {} virtual HTML routes to {}", map.len(), out.display());
    Ok(())
}
