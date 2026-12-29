use anyhow::{anyhow, Result};
use chrono::{DateTime, NaiveDate, NaiveDateTime, TimeZone, Utc};
use serde_json::{Map, Value};

/// Mirrors hexo-front-matter `escapeYAML`: tabs after a newline become two spaces each.
pub fn escape_yaml_tabs(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        out.push(c);
        if c == '\n' {
            while chars.peek() == Some(&'\t') {
                chars.next();
                out.push_str("  ");
            }
        }
    }
    out
}

fn line_sep_len(line: &str) -> Option<(usize, char)> {
    let trimmed = line.strip_suffix('\r').unwrap_or(line);
    let ch = trimmed.chars().next()?;
    if ch != '-' && ch != ';' {
        return None;
    }
    let count = trimmed.chars().take_while(|c| *c == ch).count();
    if count < 3 {
        return None;
    }
    // The remainder after the run of separator characters must be empty (line ending).
    if trimmed.chars().skip(count).next().is_some() {
        return None;
    }
    Some((count, ch))
}

/// Splits raw file text using hexo-front-matter's two supported layouts:
/// 1. Standard: leading `---`, YAML block, closing `---`.
/// 2. Legacy: YAML lines first, then a closing `---` (no opening separator).
pub fn split_frontmatter(input: &str) -> (Option<String>, String, bool) {
    // Collect (byte_start, byte_end_excluding_newline, line_str) for each line.
    let mut lines = Vec::new();
    let mut pos = 0usize;
    for part in input.split_inclusive('\n') {
        let line = part.strip_suffix('\n').unwrap_or(part);
        lines.push((pos, pos + line.len(), line));
        pos += part.len();
    }
    if pos < input.len() {
        lines.push((pos, input.len(), &input[pos..]));
    }

    if let Some((first_start, first_end, first_line)) = lines.first().copied() {
        if let Some((len, ch)) = line_sep_len(first_line) {
            let sep: String = std::iter::repeat(ch).take(len).collect();
            for (ls, le, ll) in lines.iter().skip(1) {
                if let Some((l2, c2)) = line_sep_len(ll) {
                    if c2 == ch && l2 == len && *ll == sep {
                        let data_start = first_end + 1;
                        if data_start <= *ls {
                            let data = &input[data_start..*ls];
                            let body_start = if *le < input.len() { le + 1 } else { *le };
                            let body = input[body_start..].to_string();
                            if !data.is_empty() {
                                return (Some(data.to_string()), body, ch == ';');
                            }
                        }
                    }
                }
            }
            // Started with a separator but no matching close: content is untouched.
            let _ = first_start;
            return (None, input.to_owned(), false);
        }
    }

    // Legacy format: first separator line closes the YAML block.
    for (ls, le, ll) in lines.iter().skip(1) {
        if line_sep_len(ll).is_some() {
            let data = &input[..*ls];
            if !data.is_empty() {
                let body_start = if *le < input.len() { le + 1 } else { *le };
                return (Some(data.to_string()), input[body_start..].to_string(), ll.starts_with(';'));
            }
        }
    }
    (None, input.to_owned(), false)
}

pub fn parse(input: &str) -> Result<(Map<String, Value>, String)> {
    let (raw_fm, body, json_mode) = split_frontmatter(input);
    let Some(raw_fm) = raw_fm else {
        return Ok((Map::new(), body));
    };
    let fm: Map<String, Value> = if json_mode {
        // JSON-mode front matter in hexo-front-matter is `{...}` inner content.
        serde_json::from_str(&format!("{{{raw_fm}}}"))
            .map_err(|e| anyhow!("invalid JSON front matter: {e}"))?
    } else {
        let escaped = escape_yaml_tabs(&raw_fm);
        let v: Value = serde_yaml::from_str(&escaped)
            .map_err(|e| anyhow!("invalid YAML front matter: {e}"))?;
        match v {
            Value::Object(m) => m,
            _ => return Ok((Map::new(), input.to_owned())),
        }
    };
    Ok((fm, body))
}

/// Parses a date value with Hexo's effective timezone behavior: naive date-times are local
/// wall-clock time and converted to UTC.
pub fn parse_date_value(value: Option<&Value>) -> Option<DateTime<Utc>> {
    parse_date_value_in_tz(value, crate::util::site_tz(None))
}

pub fn parse_date_value_in_tz(value: Option<&Value>, tz: chrono_tz::Tz) -> Option<DateTime<Utc>> {
    let value = value?;
    if let Some(s) = value.as_str() {
        let s = s.trim();
        if s.is_empty() {
            return None;
        }
        if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
            return Some(dt.with_timezone(&Utc));
        }
        for fmt in ["%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M"] {
            if let Ok(naive) = NaiveDateTime::parse_from_str(s, fmt) {
                return tz.from_local_datetime(&naive).single().map(|d| d.with_timezone(&Utc));
            }
        }
        if let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
            if let Some(naive) = d.and_hms_opt(0, 0, 0) {
                return tz.from_local_datetime(&naive).single().map(|x| x.with_timezone(&Utc));
            }
        }
        if let Some(epoch) = s.parse::<i64>().ok() {
            // Numeric timestamps in YAML are rare; handle seconds or milliseconds.
            return if epoch.abs() > 1_000_000_000_000 {
                DateTime::<Utc>::from_timestamp_millis(epoch)
            } else {
                DateTime::<Utc>::from_timestamp(epoch, 0)
            };
        }
    }
    None
}

pub fn normalize_str_list(fm: &Map<String, Value>, key: &str, alt: &str) -> Vec<String> {
    let val = fm.get(key).or_else(|| fm.get(alt));
    let Some(val) = val else { return Vec::new() };
    match val {
        Value::Array(items) => items.iter().filter_map(value_to_string).collect(),
        other => value_to_string(other).into_iter().collect(),
    }
}

fn value_to_string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_and_legacy_frontmatter() {
        let (fm, body) = parse("---\ntitle: Test\ndate: 2017-01-16 23:06:00\ntags: [Git, k8s]\n---\nHello").unwrap();
        assert_eq!(fm["title"], "Test");
        assert_eq!(body, "Hello");
        let dt = parse_date_value(fm.get("date")).unwrap();
        assert_eq!(dt.format("%Y-%m-%dT%H:%M").to_string(), "2017-01-16T15:06", "naive local time converted to UTC");
        let shanghai: chrono_tz::Tz = "Asia/Shanghai".parse().unwrap();
        assert_eq!(dt.with_timezone(&shanghai).format("%Y-%m-%d %H:%M").to_string(), "2017-01-16 23:06");
        assert_eq!(normalize_str_list(&fm, "tags", "tag"), vec!["Git", "k8s"]);

        let (fm2, body2) = parse("title: \"About\"\nlayout: \"page\"\n---\n\n").unwrap();
        assert_eq!(fm2["layout"], "page");
        assert!(body2.trim().is_empty());
    }
}
