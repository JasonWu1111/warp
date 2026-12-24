use std::collections::HashMap;
use std::path::{Path, PathBuf};

use dunce::canonicalize;
use pathfinder_color::ColorU;
use warpui::AssetProvider as _;

use crate::ASSETS;
use crate::appearance::Appearance;

const WARPX_LOCAL_SCHEME_PREFIX: &str = "warpx-local://local";
const MERMAID_LIBRARY_PATH: &str = "bundled/js/mermaid-11.17.2.min.js";
const MERMAID_BLOCK_OPENING_TAG: &str = "<div class=\"code-block mermaid-block\">";

/// Replaces the source of each Mermaid block with its diagram. A block that cannot be rendered
/// keeps showing its source.
const RENDER_MERMAID_BLOCKS_JS: &str = r#"
(async () => {
  const isLight = (color) => {
    const [red, green, blue] = (color.match(/[\d.]+/g) ?? []).map(Number);
    return blue === undefined ? undefined : 0.299 * red + 0.587 * green + 0.114 * blue > 140;
  };
  // Diagrams can set a node's fill without a text color, which leaves the theme's text color
  // unreadable when the fill was chosen for the opposite color scheme.
  const ensureReadableLabels = (diagram) => {
    for (const node of diagram.querySelectorAll('.node')) {
      const shape = node.querySelector('rect, polygon, circle, ellipse, path');
      const isLightFill = shape ? isLight(getComputedStyle(shape).fill) : undefined;
      if (isLightFill === undefined) continue;
      for (const label of node.querySelectorAll('foreignObject *, text, tspan')) {
        const property = label instanceof SVGElement ? 'fill' : 'color';
        if (isLight(getComputedStyle(label)[property]) === isLightFill) {
          label.style.setProperty(property, isLightFill ? '#1f1f1f' : '#f5f5f5', 'important');
        }
      }
    }
  };
  mermaid.initialize({
    startOnLoad: false,
    securityLevel: 'strict',
    suppressErrorRendering: true,
    theme: getComputedStyle(document.documentElement).colorScheme === 'dark' ? 'dark' : 'default',
    fontFamily: getComputedStyle(document.body).fontFamily,
  });
  for (const [index, block] of document.querySelectorAll('.mermaid-block').entries()) {
    const pre = block.querySelector('pre');
    try {
      const { svg } = await mermaid.render(`mermaid-diagram-${index}`, pre.textContent);
      const diagram = document.createElement('div');
      diagram.className = 'mermaid-diagram';
      diagram.innerHTML = svg;
      pre.after(diagram);
      block.classList.add('rendered');
      ensureReadableLabels(diagram);
      const image = diagram.querySelector('svg');
      const fullWidth = image.viewBox.baseVal.width;
      if (fullWidth > image.getBoundingClientRect().width + 1) {
        diagram.style.setProperty('--full-width', `${fullWidth}px`);
        diagram.classList.add('zoomable');
        diagram.addEventListener('click', () => diagram.classList.toggle('full-size'));
      }
    } catch (error) {
      const label = block.querySelector('.code-header span');
      label.textContent += ' · could not render diagram';
      label.title = error?.message ?? String(error);
      block.classList.add('failed');
    }
  }
  window.scrollToInitialFragment?.();
})();
"#;

#[derive(Clone, Debug)]
pub struct MarkdownThemeColors {
    pub bg: String,
    pub surface: String,
    pub surface_alt: String,
    pub fg: String,
    pub muted: String,
    pub border: String,
    pub accent: String,
    pub code_bg: String,
    pub is_dark: bool,
}

impl MarkdownThemeColors {
    pub fn from_appearance(appearance: &Appearance) -> Self {
        let theme = appearance.theme();
        let bg_fill = theme.background();
        let bg = bg_fill.into_solid();
        let fg = theme.foreground().into_solid();
        let surface = theme.surface_2().into_solid();
        let surface_alt = theme.surface_3().into_solid();
        let muted = theme.sub_text_color(bg_fill).into_solid();
        let border = theme.outline().into_solid();
        let accent = theme.accent().into_solid();
        let luminance = 0.299 * f32::from(bg.r) + 0.587 * f32::from(bg.g) + 0.114 * f32::from(bg.b);
        let is_dark = luminance < 128.0;

        Self {
            bg: color_to_css_hex(bg),
            surface: color_to_css_hex(surface),
            surface_alt: color_to_css_hex(surface_alt),
            fg: color_to_css_hex(fg),
            muted: color_to_css_hex(muted),
            border: color_to_css_rgba(border),
            accent: color_to_css_hex(accent),
            code_bg: color_to_css_hex(surface),
            is_dark,
        }
    }
}

fn color_to_css_hex(color: ColorU) -> String {
    format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b)
}

fn color_to_css_rgba(color: ColorU) -> String {
    if color.a == 255 {
        color_to_css_hex(color)
    } else {
        let alpha = f32::from(color.a) / 255.0;
        format!("rgba({}, {}, {}, {:.3})", color.r, color.g, color.b, alpha)
    }
}

/// Converts a local Markdown file path into a `warpx-local://local/...` base URL so
/// relative images/links resolve through the custom `WKURLSchemeHandler`.
pub fn local_markdown_base_url(path: &Path) -> Option<String> {
    let abs_path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        canonicalize(path)
            .or_else(|_| std::env::current_dir().map(|cwd| cwd.join(path)))
            .ok()?
    };
    let file_url = url::Url::from_file_path(abs_path).ok()?;
    let suffix = file_url.as_str().strip_prefix("file://")?;
    Some(format!("{WARPX_LOCAL_SCHEME_PREFIX}{suffix}"))
}

/// Parses a `warpx-local://local/...` URL back into its local filesystem path and optional `#fragment`.
pub fn local_path_and_fragment_from_warpx_url(url_str: &str) -> Option<(PathBuf, Option<String>)> {
    let suffix = url_str.strip_prefix(WARPX_LOCAL_SCHEME_PREFIX)?;
    let as_file = format!("file://{suffix}");
    let parsed = url::Url::parse(&as_file).ok()?;
    let fragment = parsed.fragment().map(str::to_owned);
    let path = parsed.to_file_path().ok()?;
    Some((path, fragment))
}

/// Computes the directory scope granted to `WarpLocalSchemeHandler` for loading relative assets.
/// Prefers the enclosing Git repository root (up to 8 parent levels) so links like `../assets/...`
/// work while keeping filesystem access bounded to the current project.
pub fn allowed_root_for_local_markdown(path: &Path) -> Option<PathBuf> {
    let abs_path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        canonicalize(path)
            .or_else(|_| std::env::current_dir().map(|cwd| cwd.join(path)))
            .ok()?
    };
    let parent = abs_path.parent()?.to_path_buf();
    let mut cursor = Some(parent.as_path());
    for _ in 0..8 {
        let Some(dir) = cursor else {
            break;
        };
        if dir.join(".git").exists() {
            return Some(dir.to_path_buf());
        }
        cursor = dir.parent();
    }
    Some(parent)
}

/// Renders a complete themed HTML document wrapping the converted Markdown body.
pub fn render_markdown_document(
    markdown: &str,
    title: &str,
    fragment: Option<&str>,
    theme: &MarkdownThemeColors,
) -> String {
    let body_html = render_markdown_to_html_body(markdown);
    let escaped_title = escape_html(title);
    let color_scheme = if theme.is_dark { "dark" } else { "light" };
    let quote_bg = if theme.is_dark {
        "rgba(255, 255, 255, 0.03)"
    } else {
        "rgba(0, 0, 0, 0.025)"
    };
    let table_stripe = if theme.is_dark {
        "rgba(255, 255, 255, 0.025)"
    } else {
        "rgba(0, 0, 0, 0.02)"
    };
    let initial_fragment_js = match fragment {
        Some(frag) if !frag.is_empty() => {
            let json_frag = serde_json::to_string(frag).unwrap_or_else(|_| "\"\"".to_string());
            format!(
                "window.scrollToInitialFragment = () => document.getElementById({json_frag})?.scrollIntoView(); window.addEventListener('DOMContentLoaded', window.scrollToInitialFragment);"
            )
        }
        _ => String::new(),
    };
    let mermaid_scripts = if body_html.contains(MERMAID_BLOCK_OPENING_TAG) {
        mermaid_scripts()
    } else {
        String::new()
    };

    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8" />
<meta name="viewport" content="width=device-width, initial-scale=1.0" />
<title>{escaped_title}</title>
<style>
:root {{
  color-scheme: {color_scheme};
  --bg: {bg};
  --surface: {surface};
  --surface-alt: {surface_alt};
  --fg: {fg};
  --muted: {muted};
  --border: {border};
  --accent: {accent};
  --code-bg: {code_bg};
  --quote-bg: {quote_bg};
  --table-stripe: {table_stripe};
}}
* {{ box-sizing: border-box; }}
html, body {{
  margin: 0;
  padding: 0;
  background: var(--bg);
  color: var(--fg);
  font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", "Segoe UI", "Helvetica Neue", Arial, sans-serif;
  font-size: 14px;
  line-height: 1.65;
  -webkit-font-smoothing: antialiased;
  overflow-wrap: break-word;
}}
.markdown-body {{
  max-width: 960px;
  margin: 0 auto;
  padding: 24px 28px 64px;
}}
.markdown-body > :first-child {{ margin-top: 0; }}
h1, h2, h3, h4, h5, h6 {{
  margin: 24px 0 12px;
  font-weight: 600;
  line-height: 1.3;
  color: var(--fg);
}}
h1 {{ font-size: 1.85em; padding-bottom: 0.3em; border-bottom: 1px solid var(--border); }}
h2 {{ font-size: 1.45em; padding-bottom: 0.25em; border-bottom: 1px solid var(--border); }}
h3 {{ font-size: 1.2em; }}
h4 {{ font-size: 1.05em; }}
p {{ margin: 0 0 14px; }}
a {{ color: var(--accent); text-decoration: none; }}
a:hover {{ text-decoration: underline; }}
strong, b {{ font-weight: 600; }}
hr {{
  height: 1px;
  border: 0;
  background: var(--border);
  margin: 24px 0;
}}
ul, ol {{
  margin: 0 0 14px;
  padding-left: 1.8em;
}}
li {{ margin: 4px 0; }}
li > p {{ margin: 4px 0; }}
li.task-list-item {{
  list-style: none;
  margin-left: -1.35em;
}}
li.task-list-item input[type="checkbox"] {{
  margin-right: 6px;
  vertical-align: middle;
}}
blockquote {{
  margin: 0 0 14px;
  padding: 8px 16px;
  border-left: 3px solid var(--accent);
  background: var(--quote-bg);
  color: var(--muted);
  border-radius: 0 6px 6px 0;
}}
blockquote > :last-child {{ margin-bottom: 0; }}
code {{
  font-family: ui-monospace, SFMono-Regular, "SF Mono", Menlo, Consolas, monospace;
  font-size: 0.88em;
  padding: 0.16em 0.42em;
  border-radius: 5px;
  background: var(--code-bg);
  border: 1px solid var(--border);
}}
.code-block {{
  position: relative;
  margin: 0 0 16px;
  border-radius: 8px;
  background: var(--code-bg);
  border: 1px solid var(--border);
  overflow: hidden;
}}
.code-header {{
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 5px 12px;
  font-size: 11px;
  color: var(--muted);
  border-bottom: 1px solid var(--border);
  background: var(--surface-alt);
}}
.code-block pre {{
  margin: 0;
  padding: 12px 14px;
  overflow-x: auto;
  line-height: 1.5;
}}
.code-block pre code {{
  padding: 0;
  border: 0;
  background: transparent;
  font-size: 12.5px;
  white-space: pre;
}}
.mermaid-block.rendered pre {{ display: none; }}
.mermaid-diagram {{
  padding: 16px;
  overflow-x: auto;
  text-align: center;
}}
.mermaid-diagram svg {{ height: auto; }}
.mermaid-diagram.zoomable {{ cursor: zoom-in; }}
.mermaid-diagram.full-size {{ cursor: zoom-out; }}
.mermaid-diagram.full-size svg {{
  width: var(--full-width);
  max-width: none !important;
}}
.copy-btn {{
  font-family: inherit;
  font-size: 11px;
  padding: 2px 8px;
  border-radius: 4px;
  border: 1px solid var(--border);
  background: var(--surface);
  color: var(--muted);
  cursor: pointer;
}}
.copy-btn:hover {{
  color: var(--fg);
  border-color: var(--accent);
}}
.code-block.no-header .copy-btn {{
  position: absolute;
  top: 8px;
  right: 8px;
  opacity: 0;
  transition: opacity 0.15s ease;
}}
.code-block.no-header:hover .copy-btn {{ opacity: 1; }}
.table-wrap {{
  width: 100%;
  overflow-x: auto;
  margin: 0 0 16px;
}}
table {{
  border-collapse: collapse;
  width: 100%;
  margin: 0 0 16px;
  font-size: 13.5px;
}}
.table-wrap table {{ margin-bottom: 0; }}
th, td {{
  border: 1px solid var(--border);
  padding: 7px 11px;
  vertical-align: top;
}}
th {{
  background: var(--surface);
  font-weight: 600;
  text-align: left;
}}
tbody tr:nth-child(even) {{ background: var(--table-stripe); }}
img {{
  max-width: 100%;
  height: auto;
  border-radius: 6px;
}}
p a img, div[align="center"] a img {{
  display: inline-block;
  vertical-align: middle;
  border-radius: 3px;
  margin: 2px 2px;
}}
div[align="center"] {{ text-align: center; }}
div[align="center"] h1 {{ border-bottom: none; }}
details {{
  margin: 0 0 12px;
  padding: 10px 14px;
  border-radius: 8px;
  border: 1px solid var(--border);
  background: var(--surface);
}}
details[open] {{ padding-bottom: 12px; }}
summary {{
  cursor: pointer;
  font-weight: 600;
  user-select: none;
  list-style: disclosure-closed inside;
}}
details[open] > summary {{
  list-style: disclosure-open inside;
  margin-bottom: 10px;
}}
kbd {{
  display: inline-block;
  padding: 2px 5px;
  font-size: 11px;
  font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  line-height: 1.2;
  color: var(--fg);
  background: var(--surface-alt);
  border: 1px solid var(--border);
  border-radius: 4px;
}}
</style>
</head>
<body>
<article class="markdown-body">
{body_html}
</article>
<script>
document.addEventListener('click', (e) => {{
  const btn = e.target.closest('.copy-btn');
  if (!btn) return;
  const code = btn.closest('.code-block')?.querySelector('pre code')?.textContent ?? '';
  navigator.clipboard?.writeText(code).then(() => {{
    const prev = btn.textContent;
    btn.textContent = 'Copied';
    setTimeout(() => {{ btn.textContent = prev; }}, 1200);
  }}).catch(() => {{}});
}});
{initial_fragment_js}
</script>
{mermaid_scripts}
</body>
</html>"#,
        bg = theme.bg,
        surface = theme.surface,
        surface_alt = theme.surface_alt,
        fg = theme.fg,
        muted = theme.muted,
        border = theme.border,
        accent = theme.accent,
        code_bg = theme.code_bg,
    )
}

/// Returns the script elements that draw the Mermaid blocks of a page.
fn mermaid_scripts() -> String {
    match ASSETS.get(MERMAID_LIBRARY_PATH) {
        Ok(library) => {
            let library = String::from_utf8_lossy(&library);
            format!("<script>{library}</script>\n<script>{RENDER_MERMAID_BLOCKS_JS}</script>")
        }
        Err(error) => {
            log::error!("Failed to load the Mermaid library: {error:#}");
            String::new()
        }
    }
}

type RefMap = HashMap<String, (String, Option<String>)>;

#[derive(Default)]
struct Slugger {
    counts: HashMap<String, usize>,
}

impl Slugger {
    fn slug(&mut self, heading: &str) -> String {
        let stripped = strip_markdown_and_tags_for_slug(heading);
        let mut base = String::new();
        for ch in stripped.trim().chars() {
            if ch.is_alphanumeric() || ch == '-' || ch == '_' {
                for lower in ch.to_lowercase() {
                    base.push(lower);
                }
            } else if ch.is_whitespace() {
                base.push('-');
            }
        }
        if base.is_empty() {
            base.push_str("section");
        }
        let entry = self.counts.entry(base.clone()).or_insert(0);
        let idx = *entry;
        *entry += 1;
        if idx == 0 {
            base
        } else {
            format!("{base}-{idx}")
        }
    }
}

fn strip_markdown_and_tags_for_slug(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            '`' | '*' | '~' if !in_tag => {}
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

/// Converts GitHub-Flavored Markdown (with embedded HTML passthrough) to an HTML fragment.
pub fn render_markdown_to_html_body(markdown: &str) -> String {
    let normalized = markdown.replace("\r\n", "\n").replace('\r', "\n");
    let raw_lines: Vec<&str> = normalized.split('\n').collect();
    let (lines, refs) = extract_reference_definitions(&raw_lines);
    let mut slugger = Slugger::default();
    let mut out = String::with_capacity(markdown.len() * 2);
    render_blocks(&lines, &refs, &mut slugger, &mut out);
    out
}

fn extract_reference_definitions<'a>(raw_lines: &[&'a str]) -> (Vec<&'a str>, RefMap) {
    let mut kept = Vec::with_capacity(raw_lines.len());
    let mut refs = HashMap::new();
    let mut fence: Option<(char, usize)> = None;

    for &line in raw_lines {
        if let Some((fch, flen)) = fence {
            kept.push(line);
            if is_closing_fence(line, fch, flen) {
                fence = None;
            }
            continue;
        }
        if let Some((fch, flen, _)) = parse_opening_fence(line) {
            fence = Some((fch, flen));
            kept.push(line);
            continue;
        }
        if let Some((label, url, title)) = parse_reference_definition(line) {
            refs.entry(label).or_insert((url, title));
            continue;
        }
        kept.push(line);
    }

    (kept, refs)
}

fn parse_reference_definition(line: &str) -> Option<(String, String, Option<String>)> {
    let trimmed = line.trim_start();
    if line.len() - trimmed.len() > 3 || !trimmed.starts_with('[') {
        return None;
    }
    let close = trimmed.find("]:")?;
    let label = trimmed[1..close].trim();
    if label.is_empty() || label.contains('[') || label.contains(']') {
        return None;
    }
    let rest = trimmed[close + 2..].trim();
    if rest.is_empty() {
        return None;
    }
    let (url, after_url) = if let Some(inner) = rest.strip_prefix('<') {
        let end = inner.find('>')?;
        (&inner[..end], inner[end + 1..].trim())
    } else {
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        (&rest[..end], rest[end..].trim())
    };
    if url.is_empty() {
        return None;
    }
    let title = if after_url.is_empty() {
        None
    } else if (after_url.starts_with('"') && after_url.ends_with('"') && after_url.len() >= 2)
        || (after_url.starts_with('\'') && after_url.ends_with('\'') && after_url.len() >= 2)
        || (after_url.starts_with('(') && after_url.ends_with(')') && after_url.len() >= 2)
    {
        Some(after_url[1..after_url.len() - 1].to_string())
    } else {
        return None;
    };
    Some((normalize_ref_label(label), url.to_string(), title))
}

fn normalize_ref_label(label: &str) -> String {
    label
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn parse_opening_fence(line: &str) -> Option<(char, usize, &str)> {
    let leading = line.bytes().take_while(|&b| b == b' ').count();
    if leading > 3 {
        return None;
    }
    let rest = &line[leading..];
    let fence_char = rest.chars().next()?;
    if fence_char != '`' && fence_char != '~' {
        return None;
    }
    let fence_len = rest.chars().take_while(|&c| c == fence_char).count();
    if fence_len < 3 {
        return None;
    }
    let info = rest[fence_len..].trim();
    if fence_char == '`' && info.contains('`') {
        return None;
    }
    Some((fence_char, fence_len, info))
}

fn is_closing_fence(line: &str, fence_char: char, min_len: usize) -> bool {
    let leading = line.bytes().take_while(|&b| b == b' ').count();
    if leading > 3 {
        return false;
    }
    let trimmed = line[leading..].trim_end();
    trimmed.len() >= min_len && trimmed.chars().all(|c| c == fence_char)
}

fn is_horizontal_rule(line: &str) -> bool {
    let leading = line.bytes().take_while(|&b| b == b' ').count();
    if leading > 3 {
        return false;
    }
    let mut marker: Option<char> = None;
    let mut count = 0usize;
    for ch in line[leading..].chars() {
        if ch.is_whitespace() {
            continue;
        }
        if matches!(ch, '-' | '*' | '_') {
            match marker {
                None => {
                    marker = Some(ch);
                    count = 1;
                }
                Some(m) if m == ch => count += 1,
                Some(_) => return false,
            }
        } else {
            return false;
        }
    }
    count >= 3
}

fn parse_atx_heading(line: &str) -> Option<(usize, &str)> {
    let leading = line.bytes().take_while(|&b| b == b' ').count();
    if leading > 3 {
        return None;
    }
    let rest = &line[leading..];
    let level = rest.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let after = &rest[level..];
    if !after.is_empty() && !after.starts_with(' ') && !after.starts_with('\t') {
        return None;
    }
    let content = after.trim();
    let trimmed_end = content.trim_end_matches('#');
    let final_content = if trimmed_end.len() < content.len()
        && (trimmed_end.is_empty() || trimmed_end.ends_with(' '))
    {
        trimmed_end.trim_end()
    } else {
        content
    };
    Some((level, final_content))
}

fn parse_setext_underline(line: &str) -> Option<usize> {
    let leading = line.bytes().take_while(|&b| b == b' ').count();
    if leading > 3 {
        return None;
    }
    let trimmed = line[leading..].trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.chars().all(|c| c == '=') {
        Some(1)
    } else if trimmed.chars().all(|c| c == '-') {
        Some(2)
    } else {
        None
    }
}

/// Identifies standalone single-line HTML tags (containers like `<div align="center">`,
/// `<details>`, `<summary>...</summary>`, closing tags like `</div>`, `</details>`, or void tags
/// like `<img ...>`) that should pass through verbatim without swallowing subsequent Markdown lines.
fn is_standalone_html_line(line: &str) -> bool {
    let trimmed = line.trim();
    if !trimmed.starts_with('<') || !trimmed.ends_with('>') {
        return false;
    }
    if trimmed.starts_with("<!--") && trimmed.ends_with("-->") {
        return true;
    }
    let Some(tag_name) = leading_html_tag_name(trimmed) else {
        return false;
    };
    let is_closing = trimmed.starts_with("</");
    if is_closing {
        return matches!(
            tag_name.as_str(),
            "div"
                | "details"
                | "summary"
                | "section"
                | "center"
                | "p"
                | "aside"
                | "header"
                | "footer"
        );
    }
    matches!(
        tag_name.as_str(),
        "div" | "details" | "summary" | "section" | "center" | "img" | "br" | "hr" | "aside"
    )
}

/// Identifies block-level HTML tags that should pass through verbatim across multiple lines
/// until their matching closing tag (e.g., `<table>...</table>`, `<pre>...</pre>`, `<figure>...</figure>`).
fn multiline_html_block_tag(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if !trimmed.starts_with('<') || trimmed.starts_with("</") || trimmed.starts_with("<!--") {
        return None;
    }
    let tag_name = leading_html_tag_name(trimmed)?;
    if matches!(
        tag_name.as_str(),
        "table"
            | "pre"
            | "style"
            | "script"
            | "svg"
            | "figure"
            | "picture"
            | "video"
            | "audio"
            | "ul"
            | "ol"
            | "dl"
            | "iframe"
    ) {
        Some(tag_name)
    } else {
        None
    }
}

fn leading_html_tag_name(trimmed: &str) -> Option<String> {
    let rest = trimmed
        .strip_prefix("</")
        .or_else(|| trimmed.strip_prefix('<'))?;
    let name: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    if name.is_empty() {
        return None;
    }
    let next = rest[name.len()..].chars().next()?;
    if next == '>' || next == '/' || next.is_whitespace() {
        Some(name.to_ascii_lowercase())
    } else {
        None
    }
}

fn count_tag_delta(line: &str, tag_name: &str) -> isize {
    let lower = line.to_ascii_lowercase();
    let open_prefix = format!("<{tag_name}");
    let close_prefix = format!("</{tag_name}");
    let mut delta = 0isize;

    let mut pos = 0;
    while let Some(idx) = lower[pos..].find(&open_prefix) {
        let abs = pos + idx + open_prefix.len();
        if lower[abs..]
            .chars()
            .next()
            .is_some_and(|c| c == '>' || c == '/' || c.is_whitespace())
        {
            delta += 1;
        }
        pos = abs;
    }

    pos = 0;
    while let Some(idx) = lower[pos..].find(&close_prefix) {
        let abs = pos + idx + close_prefix.len();
        if lower[abs..]
            .chars()
            .next()
            .is_some_and(|c| c == '>' || c.is_whitespace())
        {
            delta -= 1;
        }
        pos = abs;
    }

    delta
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CellAlign {
    None,
    Left,
    Center,
    Right,
}

fn split_table_cells(line: &str) -> Vec<String> {
    let trimmed = line.trim();
    let inner = trimmed.strip_prefix('|').unwrap_or(trimmed);
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    let mut cells = Vec::new();
    let mut current = String::new();
    let mut chars = inner.chars().peekable();
    let mut in_code = false;

    while let Some(ch) = chars.next() {
        match ch {
            '\\' if !in_code => {
                if chars.peek() == Some(&'|') {
                    chars.next();
                    current.push('|');
                } else {
                    current.push('\\');
                }
            }
            '`' => {
                in_code = !in_code;
                current.push('`');
            }
            '|' if !in_code => {
                cells.push(current.trim().to_string());
                current.clear();
            }
            _ => current.push(ch),
        }
    }
    cells.push(current.trim().to_string());
    cells
}

fn parse_table_separator(line: &str) -> Option<Vec<CellAlign>> {
    let trimmed = line.trim();
    if !trimmed.contains('-') || !trimmed.contains('|') {
        return None;
    }
    let cells = split_table_cells(trimmed);
    if cells.is_empty() {
        return None;
    }
    let mut aligns = Vec::with_capacity(cells.len());
    for cell in cells {
        let c = cell.trim();
        if c.is_empty() || !c.chars().all(|ch| ch == '-' || ch == ':') {
            return None;
        }
        let dash_count = c.chars().filter(|&ch| ch == '-').count();
        if dash_count == 0 {
            return None;
        }
        let left = c.starts_with(':');
        let right = c.ends_with(':');
        aligns.push(match (left, right) {
            (true, true) => CellAlign::Center,
            (true, false) => CellAlign::Left,
            (false, true) => CellAlign::Right,
            (false, false) => CellAlign::None,
        });
    }
    Some(aligns)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ListKind {
    Unordered,
    Ordered(usize),
}

struct ListMarker<'a> {
    indent: usize,
    content_indent: usize,
    kind: ListKind,
    rest: &'a str,
}

fn parse_list_marker(line: &str) -> Option<ListMarker<'_>> {
    let indent = line.bytes().take_while(|&b| b == b' ').count();
    let rest = &line[indent..];
    if let Some(after) = rest
        .strip_prefix("- ")
        .or_else(|| rest.strip_prefix("* "))
        .or_else(|| rest.strip_prefix("+ "))
    {
        return Some(ListMarker {
            indent,
            content_indent: indent + 2,
            kind: ListKind::Unordered,
            rest: after,
        });
    }
    let digits_len = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
    if (1..=9).contains(&digits_len) {
        let after_digits = &rest[digits_len..];
        if let Some(after) = after_digits
            .strip_prefix(". ")
            .or_else(|| after_digits.strip_prefix(") "))
        {
            let start = rest[..digits_len].parse::<usize>().ok()?;
            return Some(ListMarker {
                indent,
                content_indent: indent + digits_len + 2,
                kind: ListKind::Ordered(start),
                rest: after,
            });
        }
    }
    None
}

fn starts_new_block(lines: &[&str], i: usize) -> bool {
    let line = lines[i];
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return true;
    }
    if parse_opening_fence(line).is_some()
        || parse_atx_heading(line).is_some()
        || is_horizontal_rule(line)
        || trimmed.starts_with('>')
        || parse_list_marker(line).is_some()
        || trimmed.starts_with("<!--")
        || is_standalone_html_line(line)
        || multiline_html_block_tag(line).is_some()
    {
        return true;
    }
    if i + 1 < lines.len() && line.contains('|') && parse_table_separator(lines[i + 1]).is_some() {
        return true;
    }
    false
}

fn render_blocks(lines: &[&str], refs: &RefMap, slugger: &mut Slugger, out: &mut String) {
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // Fenced code blocks.
        if let Some((fch, flen, info)) = parse_opening_fence(line) {
            let lang = info.split_whitespace().next().unwrap_or("");
            i += 1;
            let mut code_lines = Vec::new();
            while i < lines.len() && !is_closing_fence(lines[i], fch, flen) {
                code_lines.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            let code_body = escape_html(&code_lines.join("\n"));
            if lang.is_empty() {
                out.push_str("<div class=\"code-block no-header\"><button class=\"copy-btn\" type=\"button\">Copy</button><pre><code>");
                out.push_str(&code_body);
                out.push_str("</code></pre></div>\n");
            } else {
                let escaped_lang = escape_html(lang);
                out.push_str(if lang.eq_ignore_ascii_case("mermaid") {
                    MERMAID_BLOCK_OPENING_TAG
                } else {
                    "<div class=\"code-block\">"
                });
                out.push_str("<div class=\"code-header\"><span>");
                out.push_str(&escaped_lang);
                out.push_str("</span><button class=\"copy-btn\" type=\"button\">Copy</button></div><pre><code class=\"language-");
                out.push_str(&escaped_lang);
                out.push_str("\">");
                out.push_str(&code_body);
                out.push_str("</code></pre></div>\n");
            }
            continue;
        }

        // HTML comments.
        if trimmed.starts_with("<!--") {
            while i < lines.len() {
                out.push_str(lines[i]);
                out.push('\n');
                let done = lines[i].contains("-->");
                i += 1;
                if done {
                    break;
                }
            }
            continue;
        }

        // Multi-line raw HTML blocks (e.g. <table>...</table>, <figure>...</figure>).
        if let Some(tag_name) = multiline_html_block_tag(line) {
            let mut depth = 0isize;
            while i < lines.len() {
                let current = lines[i];
                depth += count_tag_delta(current, &tag_name);
                out.push_str(current);
                out.push('\n');
                i += 1;
                if depth <= 0 {
                    break;
                }
            }
            continue;
        }

        // Standalone HTML container / void lines (e.g. <div align="center">, <details>, <summary>, <img>).
        if is_standalone_html_line(line) {
            out.push_str(trimmed);
            out.push('\n');
            i += 1;
            continue;
        }

        // ATX headings.
        if let Some((level, content)) = parse_atx_heading(line) {
            let slug = slugger.slug(content);
            out.push_str(&format!("<h{level} id=\"{slug}\">"));
            out.push_str(&render_inline(content, refs));
            out.push_str(&format!("</h{level}>\n"));
            i += 1;
            continue;
        }

        // Horizontal rules.
        if is_horizontal_rule(line) {
            out.push_str("<hr />\n");
            i += 1;
            continue;
        }

        // Blockquotes.
        if trimmed.starts_with('>') {
            let mut quote_lines = Vec::new();
            while i < lines.len() {
                let l = lines[i].trim_start();
                if let Some(after) = l.strip_prefix('>') {
                    quote_lines.push(after.strip_prefix(' ').unwrap_or(after));
                    i += 1;
                } else {
                    break;
                }
            }
            out.push_str("<blockquote>\n");
            render_blocks(&quote_lines, refs, slugger, out);
            out.push_str("</blockquote>\n");
            continue;
        }

        // GFM tables.
        if i + 1 < lines.len()
            && line.contains('|')
            && let Some(aligns) = parse_table_separator(lines[i + 1])
        {
            let headers = split_table_cells(line);
            if headers.len() == aligns.len() {
                i += 2;
                out.push_str("<div class=\"table-wrap\"><table><thead><tr>");
                for (cell, align) in headers.iter().zip(aligns.iter()) {
                    let style = match align {
                        CellAlign::None => "",
                        CellAlign::Left => " style=\"text-align:left\"",
                        CellAlign::Center => " style=\"text-align:center\"",
                        CellAlign::Right => " style=\"text-align:right\"",
                    };
                    out.push_str(&format!("<th{style}>{}</th>", render_inline(cell, refs)));
                }
                out.push_str("</tr></thead><tbody>");
                while i < lines.len() {
                    let row_line = lines[i];
                    let row_trimmed = row_line.trim();
                    if row_trimmed.is_empty()
                        || !row_trimmed.contains('|')
                        || is_standalone_html_line(row_line)
                        || parse_atx_heading(row_line).is_some()
                        || parse_opening_fence(row_line).is_some()
                    {
                        break;
                    }
                    let row_cells = split_table_cells(row_line);
                    out.push_str("<tr>");
                    for (col_idx, align) in aligns.iter().enumerate() {
                        let style = match align {
                            CellAlign::None => "",
                            CellAlign::Left => " style=\"text-align:left\"",
                            CellAlign::Center => " style=\"text-align:center\"",
                            CellAlign::Right => " style=\"text-align:right\"",
                        };
                        let cell_text = row_cells.get(col_idx).map(String::as_str).unwrap_or("");
                        out.push_str(&format!(
                            "<td{style}>{}</td>",
                            render_inline(cell_text, refs)
                        ));
                    }
                    out.push_str("</tr>");
                    i += 1;
                }
                out.push_str("</tbody></table></div>\n");
                continue;
            }
        }

        // Lists (unordered, ordered, task lists, nested lists).
        if let Some(first_marker) = parse_list_marker(line) {
            let base_indent = first_marker.indent;
            let is_ordered = matches!(first_marker.kind, ListKind::Ordered(_));
            match first_marker.kind {
                ListKind::Unordered => out.push_str("<ul>\n"),
                ListKind::Ordered(1) => out.push_str("<ol>\n"),
                ListKind::Ordered(start) => out.push_str(&format!("<ol start=\"{start}\">\n")),
            }

            while i < lines.len() {
                let Some(marker) = parse_list_marker(lines[i]) else {
                    break;
                };
                if marker.indent != base_indent
                    || matches!(marker.kind, ListKind::Ordered(_)) != is_ordered
                {
                    break;
                }

                let content_indent = marker.content_indent;
                let mut item_first = marker.rest;
                let mut task_checked: Option<bool> = None;
                if !is_ordered {
                    if let Some(after) = item_first
                        .strip_prefix("[x] ")
                        .or_else(|| item_first.strip_prefix("[X] "))
                    {
                        task_checked = Some(true);
                        item_first = after;
                    } else if let Some(after) = item_first.strip_prefix("[ ] ") {
                        task_checked = Some(false);
                        item_first = after;
                    }
                }

                let mut item_lines = vec![item_first];
                i += 1;

                while i < lines.len() {
                    let next = lines[i];
                    if next.trim().is_empty() {
                        // Look ahead: stay in list item if followed by an indented line.
                        let mut look = i + 1;
                        while look < lines.len() && lines[look].trim().is_empty() {
                            look += 1;
                        }
                        if look < lines.len() {
                            let next_indent =
                                lines[look].bytes().take_while(|&b| b == b' ').count();
                            if next_indent >= content_indent {
                                item_lines.push("");
                                i += 1;
                                continue;
                            }
                        }
                        break;
                    }
                    let next_indent = next.bytes().take_while(|&b| b == b' ').count();
                    if let Some(next_marker) = parse_list_marker(next)
                        && next_marker.indent <= base_indent
                    {
                        break;
                    }
                    if next_indent >= base_indent + 2 {
                        let strip = next_indent.min(content_indent);
                        item_lines.push(&next[strip..]);
                        i += 1;
                    } else if !starts_new_block(lines, i) {
                        item_lines.push(next.trim_start());
                        i += 1;
                    } else {
                        break;
                    }
                }

                let has_nested_blocks = item_lines.len() > 1
                    && item_lines.iter().skip(1).any(|l| {
                        let t = l.trim();
                        t.is_empty()
                            || parse_list_marker(l).is_some()
                            || parse_opening_fence(l).is_some()
                            || t.starts_with('>')
                    });

                if let Some(checked) = task_checked {
                    let checked_attr = if checked { " checked" } else { "" };
                    out.push_str(&format!(
                        "<li class=\"task-list-item\"><input type=\"checkbox\" disabled{checked_attr} />"
                    ));
                } else {
                    out.push_str("<li>");
                }

                if has_nested_blocks {
                    render_blocks(&item_lines, refs, slugger, out);
                } else {
                    let joined = join_paragraph_lines(&item_lines);
                    out.push_str(&render_inline(&joined, refs));
                }
                out.push_str("</li>\n");

                // Skip single blank lines between loose list items of the same list.
                let mut look = i;
                while look < lines.len() && lines[look].trim().is_empty() {
                    look += 1;
                }
                if look > i
                    && look < lines.len()
                    && let Some(next_marker) = parse_list_marker(lines[look])
                    && next_marker.indent == base_indent
                    && matches!(next_marker.kind, ListKind::Ordered(_)) == is_ordered
                {
                    i = look;
                }
            }

            out.push_str(if is_ordered { "</ol>\n" } else { "</ul>\n" });
            continue;
        }

        // Paragraph (or Setext heading).
        let mut para_lines = vec![line];
        i += 1;
        let mut setext_level = None;
        while i < lines.len() {
            if para_lines.len() == 1
                && let Some(level) = parse_setext_underline(lines[i])
            {
                setext_level = Some(level);
                i += 1;
                break;
            }
            if starts_new_block(lines, i) {
                break;
            }
            para_lines.push(lines[i]);
            i += 1;
        }

        if let Some(level) = setext_level {
            let content = para_lines[0].trim();
            let slug = slugger.slug(content);
            out.push_str(&format!("<h{level} id=\"{slug}\">"));
            out.push_str(&render_inline(content, refs));
            out.push_str(&format!("</h{level}>\n"));
        } else {
            let joined = join_paragraph_lines(&para_lines);
            out.push_str("<p>");
            out.push_str(&render_inline(&joined, refs));
            out.push_str("</p>\n");
        }
    }
}

fn join_paragraph_lines(lines: &[&str]) -> String {
    let mut joined = String::new();
    for (idx, line) in lines.iter().enumerate() {
        if idx > 0 {
            if joined.ends_with("  ") {
                joined.truncate(joined.trim_end_matches(' ').len());
                joined.push_str("<br />\n");
            } else if joined.ends_with('\\') {
                joined.pop();
                joined.push_str("<br />\n");
            } else {
                joined.push('\n');
            }
        }
        joined.push_str(line.trim_start());
    }
    joined
}

fn render_inline(input: &str, refs: &RefMap) -> String {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len + 16);
    let mut i = 0;

    while i < len {
        let rest = &input[i..];
        let b = bytes[i];

        // Backslash escape for ASCII punctuation.
        if b == b'\\' && i + 1 < len && bytes[i + 1].is_ascii_punctuation() {
            push_escaped_char(&mut out, bytes[i + 1] as char);
            i += 2;
            continue;
        }

        // Inline code span.
        if b == b'`'
            && let Some((code_text, consumed)) = parse_code_span(rest)
        {
            out.push_str("<code>");
            out.push_str(&escape_html(code_text));
            out.push_str("</code>");
            i += consumed;
            continue;
        }

        // Inline HTML comment, autolink `<https://...>`, or inline HTML tag.
        if b == b'<' {
            if let Some(end) = rest.strip_prefix("<!--").and_then(|s| s.find("-->")) {
                let total = 4 + end + 3;
                out.push_str(&rest[..total]);
                i += total;
                continue;
            }
            if let Some((url, consumed)) = parse_angle_autolink(rest) {
                let escaped_url = escape_attr(url);
                let escaped_label = escape_html(url);
                out.push_str(&format!("<a href=\"{escaped_url}\">{escaped_label}</a>"));
                i += consumed;
                continue;
            }
            if let Some(consumed) = parse_inline_html_tag(rest) {
                out.push_str(&rest[..consumed]);
                i += consumed;
                continue;
            }
        }

        // Image `![alt](url)` or `![alt][ref]`.
        if b == b'!'
            && i + 1 < len
            && bytes[i + 1] == b'['
            && let Some((alt, dest, title, consumed)) = parse_bracketed_link(&rest[1..], refs)
        {
            let escaped_src = escape_attr(&dest);
            let escaped_alt = escape_attr(alt);
            out.push_str(&format!("<img src=\"{escaped_src}\" alt=\"{escaped_alt}\""));
            if let Some(t) = title {
                out.push_str(&format!(" title=\"{}\"", escape_attr(&t)));
            }
            out.push_str(" />");
            i += 1 + consumed;
            continue;
        }

        // Link `[label](url)` or `[label][ref]` (supports nested `[![img](...)](...)`).
        if b == b'['
            && let Some((label, dest, title, consumed)) = parse_bracketed_link(rest, refs)
        {
            let escaped_href = escape_attr(&dest);
            out.push_str(&format!("<a href=\"{escaped_href}\""));
            if let Some(t) = title {
                out.push_str(&format!(" title=\"{}\"", escape_attr(&t)));
            }
            out.push('>');
            out.push_str(&render_inline(label, refs));
            out.push_str("</a>");
            i += consumed;
            continue;
        }

        // Strikethrough `~~...~~`.
        if rest.starts_with("~~")
            && let Some((inner, consumed)) = parse_delimited_span(rest, "~~")
        {
            out.push_str("<del>");
            out.push_str(&render_inline(inner, refs));
            out.push_str("</del>");
            i += consumed;
            continue;
        }

        // Bold + italic `***...***`.
        if rest.starts_with("***")
            && let Some((inner, consumed)) = parse_delimited_span(rest, "***")
        {
            out.push_str("<strong><em>");
            out.push_str(&render_inline(inner, refs));
            out.push_str("</em></strong>");
            i += consumed;
            continue;
        }

        // Bold `**...**` or `__...__`.
        if rest.starts_with("**")
            && let Some((inner, consumed)) = parse_delimited_span(rest, "**")
        {
            out.push_str("<strong>");
            out.push_str(&render_inline(inner, refs));
            out.push_str("</strong>");
            i += consumed;
            continue;
        }
        if rest.starts_with("__")
            && is_underscore_open_boundary(input, i)
            && let Some((inner, consumed)) = parse_underscore_span(input, i, "__")
        {
            out.push_str("<strong>");
            out.push_str(&render_inline(inner, refs));
            out.push_str("</strong>");
            i += consumed;
            continue;
        }

        // Italic `*...*` or `_..._`.
        if b == b'*'
            && !rest.starts_with("**")
            && let Some((inner, consumed)) = parse_delimited_span(rest, "*")
        {
            out.push_str("<em>");
            out.push_str(&render_inline(inner, refs));
            out.push_str("</em>");
            i += consumed;
            continue;
        }
        if b == b'_'
            && !rest.starts_with("__")
            && is_underscore_open_boundary(input, i)
            && let Some((inner, consumed)) = parse_underscore_span(input, i, "_")
        {
            out.push_str("<em>");
            out.push_str(&render_inline(inner, refs));
            out.push_str("</em>");
            i += consumed;
            continue;
        }

        // Bare HTTP(S) autolink.
        if (rest.starts_with("https://") || rest.starts_with("http://"))
            && is_autolink_boundary(input, i)
            && let Some((url, consumed)) = parse_bare_url(rest)
        {
            let escaped_url = escape_attr(url);
            let escaped_label = escape_html(url);
            out.push_str(&format!("<a href=\"{escaped_url}\">{escaped_label}</a>"));
            i += consumed;
            continue;
        }

        // Preserve existing HTML entities (e.g. `&amp;`, `&#123;`), otherwise escape `&`.
        if b == b'&' {
            if let Some(consumed) = parse_html_entity(rest) {
                out.push_str(&rest[..consumed]);
                i += consumed;
                continue;
            }
            out.push_str("&amp;");
            i += 1;
            continue;
        }

        let ch = rest.chars().next().unwrap();
        push_escaped_char(&mut out, ch);
        i += ch.len_utf8();
    }

    out
}

fn parse_code_span(rest: &str) -> Option<(&str, usize)> {
    let ticks = rest.bytes().take_while(|&b| b == b'`').count();
    if ticks == 0 {
        return None;
    }
    let after_open = &rest[ticks..];
    let mut pos = 0;
    while pos < after_open.len() {
        if after_open.as_bytes()[pos] == b'`' {
            let run = after_open[pos..].bytes().take_while(|&b| b == b'`').count();
            if run == ticks {
                let mut inner = &after_open[..pos];
                if inner.len() >= 2
                    && inner.starts_with(' ')
                    && inner.ends_with(' ')
                    && !inner.bytes().all(|b| b == b' ')
                {
                    inner = &inner[1..inner.len() - 1];
                }
                return Some((inner, ticks + pos + ticks));
            }
            pos += run;
        } else {
            pos += 1;
        }
    }
    None
}

fn parse_angle_autolink(rest: &str) -> Option<(&str, usize)> {
    let inner = rest.strip_prefix('<')?;
    let end = inner.find('>')?;
    let candidate = &inner[..end];
    if candidate.contains(char::is_whitespace) || candidate.contains('<') {
        return None;
    }
    if candidate.starts_with("http://")
        || candidate.starts_with("https://")
        || candidate.starts_with("mailto:")
    {
        Some((candidate, end + 2))
    } else {
        None
    }
}

fn parse_inline_html_tag(rest: &str) -> Option<usize> {
    let bytes = rest.as_bytes();
    if bytes.len() < 3 || bytes[0] != b'<' {
        return None;
    }
    let mut idx = 1;
    if bytes[idx] == b'/' {
        idx += 1;
    }
    if idx >= bytes.len() || !bytes[idx].is_ascii_alphabetic() {
        return None;
    }
    while idx < bytes.len() && (bytes[idx].is_ascii_alphanumeric() || bytes[idx] == b'-') {
        idx += 1;
    }
    if idx >= bytes.len()
        || !(bytes[idx] == b'>' || bytes[idx] == b'/' || bytes[idx].is_ascii_whitespace())
    {
        return None;
    }
    let mut quote: Option<u8> = None;
    while idx < bytes.len() {
        let c = bytes[idx];
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == b'"' || c == b'\'' => quote = Some(c),
            None if c == b'>' => return Some(idx + 1),
            None if c == b'<' => return None,
            None => {}
        }
        idx += 1;
    }
    None
}

fn parse_bracketed_link<'a>(
    rest: &'a str,
    refs: &RefMap,
) -> Option<(&'a str, String, Option<String>, usize)> {
    let bytes = rest.as_bytes();
    if bytes.first() != Some(&b'[') {
        return None;
    }
    // Find matching `]`, allowing nested `[...]` (for `[![img](...)](...)`) and skipping code spans.
    let mut depth = 0usize;
    let mut idx = 0usize;
    let mut close_bracket = None;
    while idx < bytes.len() {
        match bytes[idx] {
            b'\\' if idx + 1 < bytes.len() => idx += 2,
            b'`' => {
                if let Some((_, span_len)) = parse_code_span(&rest[idx..]) {
                    idx += span_len;
                } else {
                    idx += 1;
                }
            }
            b'[' => {
                depth += 1;
                idx += 1;
            }
            b']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    close_bracket = Some(idx);
                    break;
                }
                idx += 1;
            }
            _ => idx += 1,
        }
    }
    let close = close_bracket?;
    let label = &rest[1..close];
    let after = &rest[close + 1..];

    // Inline link: `[label](dest "optional title")`
    if let Some(after_paren) = after.strip_prefix('(') {
        let (dest, title, dest_consumed) = parse_link_destination_and_title(after_paren)?;
        return Some((label, dest, title, close + 2 + dest_consumed));
    }

    // Reference link: `[label][ref]` or `[label][]`
    if let Some(after_bracket) = after.strip_prefix('[')
        && let Some(ref_close) = after_bracket.find(']')
    {
        let ref_key_raw = &after_bracket[..ref_close];
        let ref_key = if ref_key_raw.is_empty() {
            normalize_ref_label(label)
        } else {
            normalize_ref_label(ref_key_raw)
        };
        if let Some((url, title)) = refs.get(&ref_key) {
            return Some((label, url.clone(), title.clone(), close + 2 + ref_close + 1));
        }
    }

    // Shortcut reference link: `[label]`
    if let Some((url, title)) = refs.get(&normalize_ref_label(label)) {
        return Some((label, url.clone(), title.clone(), close + 1));
    }

    None
}

fn parse_link_destination_and_title(input: &str) -> Option<(String, Option<String>, usize)> {
    let trimmed_start = input.trim_start();
    let leading_ws = input.len() - trimmed_start.len();
    let bytes = trimmed_start.as_bytes();
    if bytes.is_empty() {
        return None;
    }

    let (dest, after_dest_offset) = if bytes[0] == b'<' {
        let end = trimmed_start[1..].find('>')?;
        (trimmed_start[1..1 + end].to_string(), 1 + end + 1)
    } else {
        let mut paren_depth = 0usize;
        let mut idx = 0usize;
        let mut dest = String::new();
        while idx < bytes.len() {
            let ch = trimmed_start[idx..].chars().next()?;
            match ch {
                '\\' if idx + 1 < bytes.len() && bytes[idx + 1].is_ascii_punctuation() => {
                    dest.push(bytes[idx + 1] as char);
                    idx += 2;
                }
                '(' => {
                    paren_depth += 1;
                    dest.push('(');
                    idx += 1;
                }
                ')' => {
                    if paren_depth == 0 {
                        break;
                    }
                    paren_depth -= 1;
                    dest.push(')');
                    idx += 1;
                }
                c if c.is_whitespace() => break,
                c => {
                    dest.push(c);
                    idx += c.len_utf8();
                }
            }
        }
        (dest, idx)
    };

    let tail = &trimmed_start[after_dest_offset..];
    let tail_trimmed = tail.trim_start();
    let tail_ws = tail.len() - tail_trimmed.len();

    if tail_trimmed.starts_with(')') {
        return Some((dest, None, leading_ws + after_dest_offset + tail_ws + 1));
    }

    let quote_char = tail_trimmed.chars().next()?;
    if !matches!(quote_char, '"' | '\'' | '(') {
        return None;
    }
    let close_quote = if quote_char == '(' { ')' } else { quote_char };
    let after_open = &tail_trimmed[1..];
    let mut title = String::new();
    let mut idx = 0usize;
    let ab = after_open.as_bytes();
    let mut closed = false;
    while idx < ab.len() {
        let ch = after_open[idx..].chars().next()?;
        if ch == '\\' && idx + 1 < ab.len() {
            title.push(ab[idx + 1] as char);
            idx += 2;
            continue;
        }
        if ch == close_quote {
            idx += 1;
            closed = true;
            break;
        }
        title.push(ch);
        idx += ch.len_utf8();
    }
    if !closed {
        return None;
    }
    let after_title = &after_open[idx..];
    let after_title_trimmed = after_title.trim_start();
    let after_title_ws = after_title.len() - after_title_trimmed.len();
    if !after_title_trimmed.starts_with(')') {
        return None;
    }
    let total = leading_ws + after_dest_offset + tail_ws + 1 + idx + after_title_ws + 1;
    Some((dest, Some(title), total))
}

fn parse_delimited_span<'a>(rest: &'a str, delim: &str) -> Option<(&'a str, usize)> {
    let after_open = rest.strip_prefix(delim)?;
    if after_open.is_empty() || after_open.starts_with(char::is_whitespace) {
        return None;
    }
    let dlen = delim.len();
    let mut idx = 0usize;
    let bytes = after_open.as_bytes();
    while idx < bytes.len() {
        if bytes[idx] == b'\\' && idx + 1 < bytes.len() {
            idx += 2;
            continue;
        }
        if bytes[idx] == b'`'
            && let Some((_, code_len)) = parse_code_span(&after_open[idx..])
        {
            idx += code_len;
            continue;
        }
        if after_open[idx..].starts_with(delim) {
            let inner = &after_open[..idx];
            if !inner.is_empty() && !inner.ends_with(char::is_whitespace) {
                return Some((inner, dlen + idx + dlen));
            }
        }
        idx += after_open[idx..].chars().next()?.len_utf8();
    }
    None
}

fn is_underscore_open_boundary(full: &str, pos: usize) -> bool {
    if pos == 0 {
        return true;
    }
    full[..pos]
        .chars()
        .next_back()
        .is_none_or(|c| !c.is_alphanumeric())
}

fn parse_underscore_span<'a>(full: &'a str, pos: usize, delim: &str) -> Option<(&'a str, usize)> {
    let rest = &full[pos..];
    let (inner, consumed) = parse_delimited_span(rest, delim)?;
    let end = pos + consumed;
    if end < full.len()
        && full[end..]
            .chars()
            .next()
            .is_some_and(char::is_alphanumeric)
    {
        return None;
    }
    Some((inner, consumed))
}

fn is_autolink_boundary(full: &str, pos: usize) -> bool {
    if pos == 0 {
        return true;
    }
    full[..pos]
        .chars()
        .next_back()
        .is_none_or(|c| c.is_whitespace() || matches!(c, '(' | '[' | '<' | '*' | '_' | '~'))
}

fn parse_bare_url(rest: &str) -> Option<(&str, usize)> {
    let mut end = rest
        .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\''))
        .unwrap_or(rest.len());
    while end > 0 {
        let candidate = &rest[..end];
        let last = candidate.chars().next_back()?;
        if matches!(last, '.' | ',' | ';' | ':' | '!' | '?' | '*' | '_' | '~') {
            end -= last.len_utf8();
        } else if last == ')' {
            let opens = candidate.chars().filter(|&c| c == '(').count();
            let closes = candidate.chars().filter(|&c| c == ')').count();
            if closes > opens {
                end -= 1;
            } else {
                break;
            }
        } else {
            break;
        }
    }
    let url = &rest[..end];
    if url == "http://" || url == "https://" {
        return None;
    }
    Some((url, end))
}

fn parse_html_entity(rest: &str) -> Option<usize> {
    let inner = rest.strip_prefix('&')?;
    let semi = inner.find(';')?;
    if semi == 0 || semi > 16 {
        return None;
    }
    let body = &inner[..semi];
    let valid = if let Some(hex) = body.strip_prefix("#x").or_else(|| body.strip_prefix("#X")) {
        !hex.is_empty() && hex.chars().all(|c| c.is_ascii_hexdigit())
    } else if let Some(dec) = body.strip_prefix('#') {
        !dec.is_empty() && dec.chars().all(|c| c.is_ascii_digit())
    } else {
        body.chars().all(|c| c.is_ascii_alphanumeric())
    };
    valid.then_some(semi + 2)
}

fn push_escaped_char(out: &mut String, ch: char) {
    match ch {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        _ => out.push(ch),
    }
}

fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        push_escaped_char(&mut out, ch);
    }
    out
}

fn escape_attr(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
#[path = "markdown_webview_tests.rs"]
mod tests;
