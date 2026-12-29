use anyhow::{anyhow, Result};
use rquickjs::{Context, Runtime};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub struct MarkdownEngine {
    _runtime: Runtime,
    context: Context,
}

#[derive(Debug, Deserialize)]
struct RenderResponse {
    html: String,
}

#[derive(Debug, Serialize)]
struct RenderRequest<'a> {
    markdown: &'a str,
    config: &'a Value,
}

impl MarkdownEngine {
    pub fn new() -> Result<Self> {
        let runtime = Runtime::new()?;
        let context = Context::full(&runtime)?;
        context.with(|ctx| -> rquickjs::Result<()> {
            ctx.eval::<(), _>(include_str!("../assets/renderer-bundle.js"))?;
            Ok(())
        })?;
        Ok(Self { _runtime: runtime, context })
    }

    pub fn render(&self, markdown: &str, config: &Value) -> Result<String> {
        let payload = serde_json::to_string(&RenderRequest { markdown, config })?;
        let script = format!("JSON.stringify(globalThis.__hexoRender({}))", serde_json::to_string(&payload)?);
        let out: String = self.context.with(|ctx| ctx.eval::<String, _>(script))?;
        let parsed: RenderResponse = serde_json::from_str(&out)?;
        Ok(parsed.html)
    }

    pub fn slugize(&self, text: &str) -> Result<String> {
        let script = format!("globalThis.__hexoSlugize({})", serde_json::to_string(text)?);
        self.context.with(|ctx| ctx.eval::<String, _>(script)).map_err(|e| anyhow!(e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_markdown_and_highlight() {
        let engine = MarkdownEngine::new().unwrap();
        let config = serde_json::json!({
            "markdownRender": {"html": true, "breaks": true, "linkify": true, "typographer": true, "quotes": "“”‘’"},
            "markdownPlugins": ["markdown-it-footnote", "markdown-it-sup", "markdown-it-sub", "markdown-it-abbr", "markdown-it-emoji"],
            "anchors": {"level": 2, "collisionSuffix": "v", "permalink": false},
            "highlight": {"enable": true, "line_number": true, "auto_detect": false}
        });
        let html = engine.render("## 你好\n\n段落 https://github.com\n\n```js\nconst a = {x: 1};\n```\n", &config).unwrap();
        assert!(html.contains("<h2 id=\"你好\">你好</h2>"), "{html}");
        assert!(html.contains("<figure class=\"highlight js\">"), "{html}");
        assert_eq!(engine.slugize("CI/CD").unwrap(), "CI-CD");
    }
}
