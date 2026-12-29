use hexo_rs::generator::{build_virtual_files, clean_manifest_files, write_to_disk};
use hexo_rs::markdown::MarkdownEngine;
use hexo_rs::model::{build_tag_views, SiteModel};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const GITMENT_SECRET: &str = "0216a1a4c0ff0f5d8264f00582d697efe7ec2250";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn shared_model() -> &'static SiteModel {
    static MODEL: OnceLock<SiteModel> = OnceLock::new();
    MODEL.get_or_init(|| {
        let engine = MarkdownEngine::new().expect("init QuickJS markdown engine");
        SiteModel::load(&repo_root(), &engine).expect("load site model")
    })
}

fn fixture_routes(name: &str) -> BTreeSet<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name);
    let list: Vec<String> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    list.into_iter().collect()
}

#[test]
fn model_and_tag_views_follow_hexo_and_merge_rules() {
    let model = shared_model();
    assert_eq!(model.posts.len(), 63, "all source posts loaded");
    assert_eq!(model.tags.len(), 102, "legacy Hexo has 102 case-sensitive tags");

    let (legacy_views, legacy_aliases) = build_tag_views(model, false);
    assert_eq!(legacy_views.len(), 102);
    assert!(legacy_aliases.is_empty());

    let (merged, aliases) = build_tag_views(model, true);
    assert_eq!(merged.len(), 96, "6 case-only tag pairs merge into 6 canonical tags");
    assert_eq!(aliases.len(), 6, "each non-canonical casing gets a redirect route");

    let collision_groups: HashMap<String, Vec<String>> = [
        ("electron", vec!["electron", "Electron"]),
        ("git", vec!["git", "Git"]),
        ("kubernetes", vec!["kubernetes", "Kubernetes"]),
        ("cookie", vec!["cookie", "Cookie"]),
        ("gogs", vec!["gogs", "Gogs"]),
        ("drone", vec!["drone", "Drone"]),
    ].into_iter().map(|(k, v)| (k.to_string(), v.into_iter().map(str::to_string).collect())).collect();

    // Non-colliding tags must keep their original slug verbatim (do NOT lowercase everything).
    for raw in &model.tags {
        let lower = raw.slug.to_lowercase();
        if !collision_groups.contains_key(&lower) {
            let tv = merged.iter().find(|tv| tv.original_names.contains(&raw.name))
                .unwrap_or_else(|| panic!("tag {} present in merged views", raw.name));
            assert_eq!(tv.slug, raw.slug, "non-colliding slug preserved");
        }
    }

    // Colliding groups merge posts (deduplicated) and pick the lowercase canonical slug.
    for (slug, names) in &collision_groups {
        let tv = merged.iter().find(|tv| tv.slug == slug.as_str()).expect("canonical lowercase tag slug");
        let expected_union: BTreeSet<usize> = model.tags.iter()
            .filter(|t| names.contains(&t.name))
            .flat_map(|t| t.posts.iter().copied())
            .collect();
        let actual: BTreeSet<usize> = tv.posts.iter().copied().collect();
        assert_eq!(actual, expected_union, "merged union post set for {slug}");
        assert_eq!(actual.len(), tv.posts.len(), "no duplicate posts in merged tag");
    }
}

#[test]
fn compat_virtual_routes_match_hexo_327_logical_routes() {
    let model = shared_model();
    let root = repo_root();
    let files = build_virtual_files(model, false, &root).expect("build compat virtual files");

    let actual_html: BTreeSet<String> = files.keys().filter(|k| k.ends_with(".html")).cloned().collect();
    let expected_html = fixture_routes("expected_html_routes.json");
    assert_eq!(expected_html.len(), 229);
    assert_eq!(actual_html, expected_html, "229 logical HTML routes match Hexo exactly");

    let actual_non_html: BTreeSet<String> = files.keys().filter(|k| !k.ends_with(".html")).cloned().collect();
    let expected_non_html = fixture_routes("expected_non_html_routes.json");
    assert_eq!(expected_non_html.len(), 98);
    assert_eq!(actual_non_html, expected_non_html, "98 non-HTML routes match Hexo exactly");

    // Compatibility HTML contains the legacy behavior: case-colliding tags exist as separate routes
    // in memory, list pages lack canonical tags, and no Atom feed is generated.
    assert!(!files.contains_key("atom.xml"));
    assert!(!files.contains_key("sitemap.xml"));
    let home = String::from_utf8(files["index.html"].clone()).unwrap();
    assert!(home.contains("href=\"/page/0/\""), "legacy paginator /page/0/ quirk preserved in compat");
}

#[test]
fn improved_mode_fixes_legacy_defects_without_touching_sources() {
    let model = shared_model();
    let root = repo_root();
    let files = build_virtual_files(model, true, &root).expect("build improved virtual files");

    assert!(files.contains_key("atom.xml"), "Atom feed generated");
    assert!(files.contains_key("sitemap.xml"), "sitemap generated");
    let atom = String::from_utf8(files["atom.xml"].clone()).unwrap();
    assert_eq!(atom.matches("<entry>").count(), 30, "Atom feed contains latest 30 posts");
    assert!(atom.contains("<link href=\"https://blog.erguotou.me/atom.xml\" rel=\"self\"/>"));
    let sitemap = String::from_utf8(files["sitemap.xml"].clone()).unwrap();
    assert!(sitemap.contains("<loc>https://blog.erguotou.me/</loc>"));
    assert!(sitemap.contains("<loc>https://blog.erguotou.me/tags/</loc>"));
    assert!(!sitemap.contains("/archives/"), "noindexed archive pages excluded from sitemap");

    for (route, bytes) in &files {
        if !route.ends_with(".html") { continue; }
        let html = String::from_utf8(bytes.clone()).unwrap();
        assert!(html.contains("<link rel=\"canonical\""), "{route} has canonical link");
        assert!(!html.contains(GITMENT_SECRET), "{route} does not leak Gitment OAuth secret");
        assert!(!html.contains("&amp;#x2F;"), "{route} OG description is not double-escaped");
        assert!(html.contains("rel=\"alternate\"") && html.contains("/atom.xml\""), "{route} advertises Atom feed");
    }

    let get = |k: &str| String::from_utf8(files[k].clone()).unwrap();
    assert!(get("index.html").contains("href=\"https://blog.erguotou.me/\""));
    assert!(get("page/2/index.html").contains("href=\"https://blog.erguotou.me/page/2/\""));
    assert!(get("tags/index.html").contains("href=\"https://blog.erguotou.me/tags/\""));
    assert!(get("categories/index.html").contains("href=\"https://blog.erguotou.me/categories/\""));
    assert!(get("tags/git/index.html").contains("href=\"https://blog.erguotou.me/tags/git/\""));

    // Legacy broken paginator links and relative post links are repaired in improved mode.
    assert!(!get("index.html").contains("href=\"/page/0/\""));
    assert!(!get("archives/index.html").contains("href=\"/archives/page/0/\""));
    assert!(get("jev-27b-vl-deployment.html").contains("href=\"/my-jev-full-journey.html\""));
    assert!(get("attachment-in-ghost.html").contains("src=\"/images/ghost/qiniu-upload.png\""));
    assert!(get("ghost-swiftype-guide.html").contains("href=\"https://blog.erguotou.me\""));

    // Posts with no explicit date in front matter must not receive a fabricated publish date.
    for sp in &model.source_pages {
        if sp.fm.get("date").is_none() {
            assert!(sp.date.is_none(), "source page {} has no synthetic date", sp.path);
        }
    }
}

#[test]
fn disk_writer_only_cleans_manifest_files() {
    let model = shared_model();
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();

    let mut v1: std::collections::BTreeMap<String, Vec<u8>> = std::collections::BTreeMap::new();
    v1.insert("index.html".into(), b"<p>v1</p>".to_vec());
    v1.insert("stale/page/index.html".into(), b"<p>old</p>".to_vec());
    write_to_disk(v1, out, true, model).unwrap();
    assert!(out.join("stale/page/index.html").is_file());

    // User-owned file never listed in our manifest must survive both updates and clean.
    std::fs::write(out.join("user-keep.txt"), b"do not touch").unwrap();

    let mut v2: std::collections::BTreeMap<String, Vec<u8>> = std::collections::BTreeMap::new();
    v2.insert("index.html".into(), b"<p>v2</p>".to_vec());
    let stats = write_to_disk(v2, out, true, model).unwrap();
    assert_eq!(stats.stale_removed, 1);
    assert!(!out.join("stale/page/index.html").exists(), "stale manifest file removed");
    assert!(!out.join("stale").exists(), "empty parent dir pruned");
    assert!(out.join("user-keep.txt").is_file());

    // On case-sensitive filesystems (e.g. Linux CI), improved mode also writes 6 tag alias
    // redirect files which are likewise recorded in the manifest. `clean` must remove exactly
    // the files listed in the manifest, and nothing else.
    let manifest_before_clean: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(out.join(".hexo-rs-generated.json")).unwrap()
    ).unwrap();
    let listed: Vec<String> = manifest_before_clean["files"].as_array().unwrap()
        .iter().map(|v| v.as_str().unwrap().to_string()).collect();
    assert!(listed.contains(&"index.html".to_string()));
    assert!(listed.iter().all(|f| out.join(f).is_file()), "all manifest files exist before clean");

    let removed = clean_manifest_files(out).unwrap();
    assert_eq!(removed, listed.len(), "clean removes exactly all files in manifest");
    for f in &listed {
        assert!(!out.join(f).exists(), "manifest-listed file removed: {f}");
    }
    assert!(out.join("user-keep.txt").is_file());
}

#[test]
fn case_sensitive_filesystem_alias_redirects_are_valid() {
    use std::collections::BTreeMap;
    let model = shared_model();
    let root = repo_root();
    let mut files = build_virtual_files(model, true, &root).unwrap();

    let before_keys: BTreeMap<String, bool> = files.keys().map(|k| (k.clone(), true)).collect();
    let added = hexo_rs::generator::add_alias_redirects(&mut files, model);
    assert_eq!(added, 6, "6 non-canonical tag casings get redirect pages on Linux");

    for (key, canonical_url) in [
        ("tags/Electron/index.html", "https://blog.erguotou.me/tags/electron/"),
        ("tags/Git/index.html", "https://blog.erguotou.me/tags/git/"),
        ("tags/Kubernetes/index.html", "https://blog.erguotou.me/tags/kubernetes/"),
        ("tags/Cookie/index.html", "https://blog.erguotou.me/tags/cookie/"),
        ("tags/Gogs/index.html", "https://blog.erguotou.me/tags/gogs/"),
        ("tags/Drone/index.html", "https://blog.erguotou.me/tags/drone/"),
    ] {
        assert!(!before_keys.contains_key(key), "alias must not overwrite canonical route {key}");
        let html = String::from_utf8(files[key].clone()).unwrap();
        assert!(html.contains(&format!("<link rel=\"canonical\" href=\"{canonical_url}\">")));
        assert!(html.contains("http-equiv=\"refresh\""));
        // The canonical target page must exist on disk in the same build (case-sensitive FS).
        let rel_target = canonical_url.trim_start_matches("https://blog.erguotou.me/");
        let rel_html = format!("{rel_target}index.html");
        assert!(files.contains_key(&rel_html), "canonical target file {rel_html} exists");
    }
}

#[test]
fn site_timezone_is_deterministic_across_os_timezones() {
    use hexo_rs::frontmatter::parse_date_value_in_tz;
    use hexo_rs::util::{format_local_date, site_tz};
    let cfg: serde_json::Value = serde_json::from_str("{}").unwrap();
    let tz = site_tz(Some(&cfg));
    assert_eq!(tz.to_string(), "Asia/Shanghai");
    let dt = parse_date_value_in_tz(Some(&serde_json::json!("2017-01-16 23:06:00")), tz).unwrap();
    assert_eq!(dt.format("%Y-%m-%dT%H:%M").to_string(), "2017-01-16T15:06");
    assert_eq!(format_local_date(dt, "YYYY-MM-DD HH:mm", &cfg), "2017-01-16 23:06");

    let custom_cfg: serde_json::Value = serde_json::from_str("{\"timezone\": \"UTC\"}").unwrap();
    assert_eq!(site_tz(Some(&custom_cfg)).to_string(), "UTC");
}
