use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use hexo_rs::generator::{clean_manifest_files, default_output_dir};
use hexo_rs::markdown::MarkdownEngine;
use hexo_rs::model::SiteModel;
use serde_json::Value;
use std::path::PathBuf;
use std::time::Instant;

#[derive(Parser, Debug)]
#[command(name = "hexo-rs", version, about = "Rust Hexo-compatible static site generator (Icarus)")]
struct Cli {
    /// Site root directory containing _config.yml and source/.
    #[arg(short = 'r', long = "root", default_value = ".")]
    root: PathBuf,

    /// Output directory (defaults to public_dir in _config.yml).
    #[arg(short = 'o', long = "output")]
    output: Option<PathBuf>,

    /// Reproduce legacy Hexo behavior byte-for-byte where possible (102 separate tags,
    /// legacy Gitment HTML, no list canonical, no feed/sitemap).
    #[arg(long = "compat")]
    compat: bool,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Remove only files recorded in hexo-rs's generation manifest.
    Clean,
    /// Generate the static site (default when no subcommand is passed).
    Generate,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let root = cli.root.canonicalize()
        .with_context(|| format!("invalid site root {}", cli.root.display()))?;
    let config_text = std::fs::read_to_string(root.join("_config.yml"))?;
    let site_config: Value = serde_yaml::from_str(&config_text)?;
    let out_dir = match &cli.output {
        Some(p) if p.is_absolute() => p.clone(),
        Some(p) => std::env::current_dir()?.join(p),
        None => default_output_dir(&root, &site_config),
    };

    if matches!(cli.command, Some(Commands::Clean)) {
        let n = clean_manifest_files(&out_dir)?;
        println!("hexo-rs clean: removed {n} previously generated files from {}", out_dir.display());
        return Ok(());
    }

    let improved = !cli.compat;
    let start = Instant::now();
    let engine = MarkdownEngine::new()?;
    let model = SiteModel::load(&root, &engine)?;
    let load_elapsed = start.elapsed();

    let build_start = Instant::now();
    let virtual_files = hexo_rs::generator::build_virtual_files(&model, improved, &root)?;
    let virtual_elapsed = build_start.elapsed();

    let write_start = Instant::now();
    let stats = hexo_rs::generator::write_to_disk(virtual_files, &out_dir, improved, &model)?;
    let write_elapsed = write_start.elapsed();

    let tag_views_len = hexo_rs::model::build_tag_views(&model, improved).0.len();
    let tag_desc = if improved {
        format!("{tag_views_len} tags (merged from {} raw tags)", model.tags.len())
    } else {
        format!("{} tags (legacy)", model.tags.len())
    };
    println!(
        "hexo-rs {}: {} posts, {}, {} HTML files written ({} routes in memory) to {} in {:?} [model {:?}, render {:?}, write {:?}]",
        if improved { "improved" } else { "compat" },
        model.posts.len(),
        tag_desc,
        stats.html_files_written,
        stats.logical_html_routes,
        out_dir.display(),
        start.elapsed(),
        load_elapsed, virtual_elapsed, write_elapsed
    );
    if improved {
        println!("Improvements enabled: canonical URLs, Atom feed (/atom.xml) + RSS link, sitemap.xml, case-collision tag merging with redirects, single-escaped OG description, safe comment fallback (no Gitment secret), deterministic ordering.");
        println!("Security note: your legacy Gitment client_secret is present in _config.icarus.yml; please rotate/revoke that OAuth app secret on GitHub.");
    }
    Ok(())
}
