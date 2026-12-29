use chrono::{DateTime, Datelike, Timelike, Utc};
use serde_json::Value;

/// Site timezone resolution: `_config.yml` `timezone:` (if set to a valid IANA name), otherwise
/// `Asia/Shanghai` (the blog author's timezone). Keeping a fixed default avoids official Hexo's
/// TZ-dependent drift when building on UTC CI runners while a developer machine is in UTC+8.
pub fn site_tz(config: Option<&Value>) -> chrono_tz::Tz {
    if let Some(cfg) = config {
        if let Some(tz_str) = cfg.get("timezone").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            if let Ok(tz) = tz_str.parse::<chrono_tz::Tz>() {
                return tz;
            }
        }
    }
    "Asia/Shanghai".parse().expect("static Asia/Shanghai timezone")
}
use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use std::sync::OnceLock;

/// encodeURI unescaped set: A-Z a-z 0-9 ; , / ? : @ & = + $ - _ . ! ~ * ' ( ) #
pub const URI_ENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b';').remove(b',').remove(b'/').remove(b'?').remove(b':').remove(b'@')
    .remove(b'&').remove(b'=').remove(b'+').remove(b'$').remove(b'-').remove(b'_')
    .remove(b'.').remove(b'!').remove(b'~').remove(b'*').remove(b'\'').remove(b'(')
    .remove(b')').remove(b'#');

/// Equivalent to hexo-util's encodeURI(decodeURI/unescape) behavior for relative paths.
pub fn encode_uri_path(input: &str) -> String {
    let decoded = percent_decode_str(input).decode_utf8_lossy();
    utf8_percent_encode(&decoded, URI_ENCODE_SET).to_string()
}

/// hexo-util `url_for` helper (relative URLs with root, keeping index.html and .html).
pub fn url_for(path: &str, config: &Value) -> String {
    if path.starts_with('#') || path.starts_with("//") || path.starts_with("http:") || path.starts_with("https:") {
        return path.to_owned();
    }
    let root = config.get("root").and_then(Value::as_str).unwrap_or("/");
    let raw = format!("{root}{path}");
    let mut collapsed = String::with_capacity(raw.len());
    let mut last_slash = false;
    for ch in raw.chars() {
        if ch == '/' {
            if !last_slash {
                collapsed.push('/');
            }
            last_slash = true;
        } else {
            collapsed.push(ch);
            last_slash = false;
        }
    }
    encode_uri_path(&collapsed)
}

/// hexo-util `encodeURL` behavior (normalizes protocol URLs like url.format).
pub fn encode_url(input: &str) -> String {
    if let Some((scheme, _)) = input.split_once(':') {
        if scheme.len() > 1 && scheme.chars().all(|c| c.is_ascii_alphabetic()) && url::Url::parse(input).is_ok() {
            if let Ok(u) = url::Url::parse(input) {
                if u.scheme() == "data" {
                    return input.to_owned();
                }
                // url.format(parsed, { unicode: true }) keeps unicode in path for non-ASCII
                // and always includes a `/` pathname for bare origins.
                let mut out = String::new();
                out.push_str(u.scheme());
                out.push_str("://");
                if let Some(host) = u.host_str() {
                    out.push_str(host);
                    if let Some(port) = u.port() {
                        out.push(':');
                        out.push_str(&port.to_string());
                    }
                }
                let path = u.path();
                if path.is_empty() {
                    out.push('/');
                } else {
                    out.push_str(&encode_uri_path_preserving_percent(path));
                }
                if let Some(q) = u.query() {
                    out.push('?');
                    out.push_str(&encode_uri_path(q));
                }
                if let Some(f) = u.fragment() {
                    out.push('#');
                    out.push_str(&encode_uri_path(f));
                }
                return out;
            }
        }
    }
    encode_uri_path(input)
}

fn encode_uri_path_preserving_percent(input: &str) -> String {
    // For URLs coming out of Url::parse, `%` sequences are already canonical.
    utf8_percent_encode(input, URI_ENCODE_SET).to_string()
}

pub fn resolve_url(base: &str, path: &str) -> String {
    if url::Url::parse(path).map(|u| u.host_str().is_some()).unwrap_or(false) {
        return path.to_owned();
    }
    if let Ok(base_url) = url::Url::parse(base) {
        if let Ok(joined) = base_url.join(path) {
            return joined.to_string();
        }
    }
    path.to_owned()
}

/// Inferno text/attribute escaping (`& < > " '`).
pub fn escape_inferno(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#039;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Mirrors Icarus `cdn()` helper with the cdnjs fixtures.
pub fn cdn(package: &str, version: &str, filename: &str, config: &Value) -> String {
    let providers = config.get("providers").and_then(Value::as_object);
    let cdn_name = providers.and_then(|p| p.get("cdn")).and_then(Value::as_str).unwrap_or("jsdelivr");
    let (mut pkg, ver, mut file) = (package.to_owned(), version.to_owned(), filename.to_owned());
    let use_cdnjs = matches!(cdn_name, "loli" | "cdnjs");
    if use_cdnjs {
        match package {
            "moment" => {
                pkg = "moment.js".into();
                file = file.strip_prefix("min/").unwrap_or(&file).to_owned();
            }
            "outdatedbrowser" => {
                pkg = "outdated-browser".into();
                file = file.strip_prefix("outdatedbrowser/").unwrap_or(&file).to_owned();
            }
            "highlight.js" => {
                if file.ends_with(".css") && !file.contains(".min.") {
                    file = format!("{}.min.css", &file[..file.len() - 4]);
                }
            }
            "clipboard" => {
                pkg = "clipboard.js".into();
            }
            "pace-js" => pkg = "pace".into(),
            _ => {}
        }
        file = file.strip_prefix("dist/").unwrap_or(&file).to_owned();
    }
    if use_cdnjs {
        format!("https://cdnjs.loli.net/ajax/libs/{pkg}/{ver}/{file}")
    } else {
        format!("https://cdn.jsdelivr.net/npm/{package}@{version}/{filename}")
    }
}

pub fn icon_cdn(config: &Value) -> String {
    let icon = config.get("providers").and_then(Value::as_object)
        .and_then(|p| p.get("iconcdn")).and_then(Value::as_str).unwrap_or("fontawesome");
    match icon {
        "loli" => "https://cdnjs.loli.net/ajax/libs/font-awesome/6.0.0/css/all.min.css".into(),
        "fontawesome" => "https://use.fontawesome.com/releases/v6.0.0/css/all.css".into(),
        custom => custom.to_owned(),
    }
}

pub fn iso_millis(dt: DateTime<Utc>) -> String {
    dt.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub fn format_local_date(dt: DateTime<Utc>, pattern: &str, config: &Value) -> String {
    let chrono_fmt = if pattern.contains('%') {
        pattern.to_string()
    } else {
        // Translate Moment tokens used by Hexo date_format configs.
        let mut out = String::with_capacity(pattern.len() + 8);
        let chars: Vec<char> = pattern.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let rest: String = chars[i..].iter().collect();
            if rest.starts_with("YYYY") {
                out.push_str("%Y"); i += 4;
            } else if rest.starts_with("MMMM") {
                out.push_str("%B"); i += 4;
            } else if rest.starts_with("MM") {
                out.push_str("%m"); i += 2;
            } else if rest.starts_with("M") {
                out.push_str("%-m"); i += 1;
            } else if rest.starts_with("DD") {
                out.push_str("%d"); i += 2;
            } else if rest.starts_with("D") {
                out.push_str("%-d"); i += 1;
            } else if rest.starts_with("HH") {
                out.push_str("%H"); i += 2;
            } else if rest.starts_with("mm") {
                out.push_str("%M"); i += 2;
            } else if rest.starts_with("ss") {
                out.push_str("%S"); i += 2;
            } else {
                out.push(chars[i]); i += 1;
            }
        }
        out
    };
    dt.with_timezone(&site_tz(Some(config))).format(&chrono_fmt).to_string()
}

/// JS `new Date(d).toLocaleString()` under Node's default en-US locale.
pub fn locale_string(dt: DateTime<Utc>, config: &Value) -> String {
    let l = dt.with_timezone(&site_tz(Some(config)));
    let h24 = l.hour();
    let ampm = if h24 < 12 { "AM" } else { "PM" };
    let h12 = if h24 % 12 == 0 { 12 } else { h24 % 12 };
    format!("{}/{}/{}, {}:{:02}:{:02} {}", l.month(), l.day(), l.year(), h12, l.minute(), l.second(), ampm)
}

pub fn word_count(raw: &str) -> usize {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"(?i)</?[a-z][^>]*>").unwrap());
    let stripped = re.replace_all(raw, "");
    let trimmed = stripped.trim();
    let mut count = 0usize;
    let mut chars = trimmed.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_alphabetic() {
            count += 1;
            while chars.peek().is_some_and(|n| n.is_ascii_alphabetic()) {
                chars.next();
            }
        } else {
            let code = c as u32;
            if (0x00ff..=0xffff).contains(&code) {
                count += 1;
            } else if code > 0xffff {
                // JS UTF-16 code units: surrogate pair counts as two matches.
                count += 2;
            }
        }
    }
    count
}

pub fn readtime_text(raw: &str) -> String {
    let words = word_count(raw);
    let seconds = (words as f64 / 150.0) * 60.0;
    let human = if seconds < 45.0 {
        "几秒".to_string()
    } else if seconds < 90.0 {
        "1 分钟".to_string()
    } else {
        format!("{} 分钟", (seconds / 60.0).round() as u64)
    };
    format!("{human}读完 (大约{words}个字)")
}

pub fn chinese_month_name(month: u32) -> &'static str {
    match month {
        1 => "一月", 2 => "二月", 3 => "三月", 4 => "四月", 5 => "五月", 6 => "六月",
        7 => "七月", 8 => "八月", 9 => "九月", 10 => "十月", 11 => "十一月", 12 => "十二月",
        _ => "",
    }
}

/// Insight generator's `minify` function.
pub fn insight_minify(html: &str) -> String {
    static HEX_RE: OnceLock<regex::Regex> = OnceLock::new();
    static DEC_RE: OnceLock<regex::Regex> = OnceLock::new();
    static WS_RE: OnceLock<regex::Regex> = OnceLock::new();
    let hex = HEX_RE.get_or_init(|| regex::Regex::new(r"&#x([\da-fA-F]+);").unwrap());
    let dec = DEC_RE.get_or_init(|| regex::Regex::new(r"&#([\d]+);").unwrap());
    let ws = WS_RE.get_or_init(|| regex::Regex::new(r"\s+").unwrap());
    let stripped = crate::filters::strip_html(html).trim().replace('\n', " ");
    let collapsed = ws.replace_all(&stripped, " ").to_string();
    let hexed = hex.replace_all(&collapsed, |caps: &regex::Captures<'_>| {
        let code = usize::from_str_radix(&caps[1], 16).unwrap_or(0);
        char::from_u32(code as u32).unwrap_or('\u{FFFD}').to_string()
    });
    dec.replace_all(&hexed, |caps: &regex::Captures<'_>| {
        let code = caps[1].parse::<u32>().unwrap_or(0);
        char::from_u32(code).unwrap_or('\u{FFFD}').to_string()
    }).into_owned()
}

pub fn utf16_truncate(s: &str, units: usize) -> String {
    let mut out = String::new();
    let mut used = 0usize;
    for ch in s.chars() {
        let len = ch.len_utf16();
        if used + len > units {
            break;
        }
        out.push(ch);
        used += len;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn url_for_encodes_unicode() {
        let cfg = json!({"root": "/", "url": "https://blog.erguotou.me"});
        assert_eq!(url_for("tags/3D打印/", &cfg), "/tags/3D%E6%89%93%E5%8D%B0/");
        assert_eq!(url_for("https://example.com/x", &cfg), "https://example.com/x");
        assert_eq!(encode_url("https://blog.erguotou.me"), "https://blog.erguotou.me/");
    }
}
