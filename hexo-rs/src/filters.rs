use regex::{Captures, Regex};
use std::sync::OnceLock;
use url::Url;

fn external_tag_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?i)<a(?:\s+?|\s+?[^<>]+?\s+?)href=["']((?:https?:|//)[^<>"']+)["'][^<>]*>"#).unwrap()
    })
}

fn is_external_link(input: &str, site_url: &str, exclude: &[String]) -> bool {
    if !(input.starts_with("//") || input.starts_with("http:") || input.starts_with("https:")) {
        return false;
    }
    let site_host = Url::parse(site_url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_else(|| site_url.to_owned());
    let candidate = if input.starts_with("//") {
        format!("http:{input}")
    } else {
        input.to_owned()
    };
    let Ok(url) = Url::parse(&candidate) else {
        return false;
    };
    let Some(host) = url.host_str() else { return false };
    if exclude.iter().any(|e| e == host) {
        return false;
    }
    host != site_host
}

pub fn apply_external_links(html: &str, site_url: &str, exclude: &[String]) -> String {
    external_tag_re()
        .replace_all(html, |caps: &Captures<'_>| {
            let full = caps.get(0).unwrap().as_str();
            let href = caps.get(1).unwrap().as_str();
            if !is_external_link(href, site_url, exclude) {
                return full.to_owned();
            }
            if Regex::new(r"(?i)target=").unwrap().is_match(full) {
                return full.to_owned();
            }
            let rel_re = Regex::new(r#"(?i)rel=["']([^<>"']*)["']"#).unwrap();
            if rel_re.is_match(full) {
                let replaced = rel_re.replace(full, |rc: &Captures<'_>| {
                    let rel = rc.get(1).unwrap().as_str();
                    if rel.contains("noopenner") {
                        rc.get(0).unwrap().as_str().to_owned()
                    } else {
                        format!("rel=\"{rel} noopener\"")
                    }
                });
                replaced.replacen("href=", "target=\"_blank\" href=", 1)
            } else {
                full.replacen("href=", "target=\"_blank\" rel=\"noopener\" href=", 1)
            }
        })
        .into_owned()
}

pub fn extract_excerpt(content: &str, explicit_excerpt: Option<&str>) -> (String, String, String) {
    if let Some(ex) = explicit_excerpt {
        return (content.to_owned(), ex.to_owned(), content.to_owned());
    }
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"(?i)<!-- ?more ?-->").unwrap());
    if let Some(m) = re.find(content) {
        let excerpt = content[..m.start()].trim().to_owned();
        let more = content[m.end()..].trim().to_owned();
        let full = format!("{}<span id=\"more\"></span>{}", &content[..m.start()], &content[m.end()..]);
        (full, excerpt, more)
    } else {
        (content.to_owned(), String::new(), content.to_owned())
    }
}

pub fn strip_html(input: &str) -> String {
    // Equivalent to hexo-util's stateful stripHTML state machine (quotes inside tags respected).
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    let mut in_comment = false;
    let mut quote: Option<char> = None;
    let mut depth = 0usize;
    let mut tag_buf = String::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if in_comment {
            tag_buf.push(c);
            if c == '>' && i >= 2 && chars[i - 1] == '-' && chars[i - 2] == '-' {
                in_comment = false;
                tag_buf.clear();
            }
        } else if !in_tag {
            if c == '<' {
                in_tag = true;
                tag_buf.clear();
                tag_buf.push(c);
            } else {
                out.push(c);
            }
        } else {
            match c {
                '<' if quote.is_none() => depth += 1,
                '>' if quote.is_none() => {
                    if depth > 0 {
                        depth -= 1;
                    } else {
                        in_tag = false;
                        quote = None;
                        tag_buf.clear();
                    }
                }
                '"' | '\'' => {
                    if quote == Some(c) {
                        quote = None;
                    } else if quote.is_none() {
                        quote = Some(c);
                    }
                    tag_buf.push(c);
                }
                '-' if tag_buf == "<!-" => {
                    in_comment = true;
                    in_tag = false;
                    tag_buf.push(c);
                }
                ' ' | '\n' if tag_buf == "<" => {
                    in_tag = false;
                    out.push_str("< ");
                    tag_buf.clear();
                }
                _ => tag_buf.push(c),
            }
        }
        i += 1;
    }
    out
}

pub fn escape_html_hexo(input: &str) -> String {
    // hexo-util escapeHTML escapes & (unless entity), < > " ' ` / =
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < input.len() {
        let ch = input[i..].chars().next().unwrap();
        let rest = &input[i..];
        match ch {
            '&' => {
                let is_entity = {
                    if let Some(after) = rest.strip_prefix("&#") {
                        if let Some(hex) = after.strip_prefix('x').or_else(|| after.strip_prefix('X')) {
                            let hex: String = hex.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
                            (1..=6).contains(&hex.len()) && hex.as_bytes().get(hex.len()).is_none_or(|b| *b == b';')
                        } else {
                            let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
                            (1..=7).contains(&digits.len()) && after.as_bytes().get(digits.len()) == Some(&b';')
                        }
                    } else {
                        let name: String = rest[1..].chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                        !name.is_empty() && rest.as_bytes().get(1 + name.len()) == Some(&b';')
                    }
                };
                if is_entity { out.push('&'); } else { out.push_str("&amp;"); }
            }
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '`' => out.push_str("&#96;"),
            '/' => out.push_str("&#x2F;"),
            '=' => out.push_str("&#x3D;"),
            _ => out.push(ch),
        }
        i += ch.len_utf8();
        let _ = bytes;
    }
    out
}
