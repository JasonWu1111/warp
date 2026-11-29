use std::path::{Path, PathBuf};

use super::*;

#[test]
fn renders_centered_html_badges_and_local_gifs() {
    let md = r#"<div align="center">

# ccish

**Claude Code's look and feel**

[![npm](https://img.shields.io/npm/v/ccish?color=d97757&label=npm)](https://www.npmjs.com/package/ccish)

<img src="docs/assets/after-ccish.gif" alt="demo" width="880">

</div>"#;

    let html = render_markdown_to_html_body(md);
    assert!(html.contains("<div align=\"center\">"));
    assert!(html.contains("<h1 id=\"ccish\">ccish</h1>"));
    assert!(html.contains("<strong>Claude Code's look and feel</strong>"));
    assert!(html.contains(
        "<a href=\"https://www.npmjs.com/package/ccish\"><img src=\"https://img.shields.io/npm/v/ccish?color=d97757&amp;label=npm\" alt=\"npm\" /></a>"
    ));
    assert!(html.contains("<img src=\"docs/assets/after-ccish.gif\" alt=\"demo\" width=\"880\">"));
    assert!(html.contains("</div>"));
}

#[test]
fn preserves_multiline_html_table_and_details_with_gfm_table_and_lists() {
    let md = r#"<table>
  <tr>
    <th>Before: <code>agy</code></th>
    <th>After: <code>ccish agy</code></th>
  </tr>
  <tr>
    <td><a href="docs/assets/before-agy.gif"><img src="docs/assets/before-agy.gif"></a></td>
    <td><a href="docs/assets/after-ccish.gif"><img src="docs/assets/after-ccish.gif"></a></td>
  </tr>
</table>

<details>
<summary><b>Options</b></summary>

| Option | Effect |
|---|---|
| `-c, --continue` | Continue session |

</details>

<details>
<summary><b>Keys</b></summary>

- Enter sends; `\` + Enter inserts newline
- [x] Done task
- [ ] Pending task

</details>"#;

    let html = render_markdown_to_html_body(md);
    assert!(html.contains("<th>Before: <code>agy</code></th>"));
    assert!(html.contains("<details>"));
    assert!(html.contains("<summary><b>Options</b></summary>"));
    assert!(html.contains("<thead><tr><th>Option</th><th>Effect</th></tr></thead>"));
    assert!(html.contains("<td><code>-c, --continue</code></td>"));
    assert!(html.contains("</details>"));
    assert!(html.contains("<code>\\</code> + Enter"));
    assert!(html.contains("<input type=\"checkbox\" disabled checked />Done task"));
    assert!(html.contains("<input type=\"checkbox\" disabled />Pending task"));
}

#[test]
fn renders_standard_markdown_features_cleanly() {
    let md = r#"## Heading

Paragraph with *italic*, **bold**, ~~strike~~, `foo_bar`, and foo_bar_baz.

> Quoted line
>
> - Quoted bullet

```sh
echo "<hello>"
```

1. First
   - Nested bullet
2. Second

[ref link][docs]

[docs]: https://example.com/docs "Docs""#;

    let html = render_markdown_to_html_body(md);
    assert!(html.contains("<h2 id=\"heading\">Heading</h2>"));
    assert!(html.contains("<em>italic</em>"));
    assert!(html.contains("<strong>bold</strong>"));
    assert!(html.contains("<del>strike</del>"));
    assert!(html.contains("<code>foo_bar</code>"));
    assert!(html.contains("foo_bar_baz"));
    assert!(html.contains("<blockquote>"));
    assert!(html.contains("language-sh"));
    assert!(html.contains("echo \"&lt;hello&gt;\""));
    assert!(html.contains("<ol>"));
    assert!(html.contains("<ul>"));
    assert!(html.contains("<a href=\"https://example.com/docs\" title=\"Docs\">ref link</a>"));
}

#[test]
fn warpx_local_url_round_trips_path_and_fragment() {
    let path = PathBuf::from("/tmp/dir with spaces/说明 README.md");
    let base = local_markdown_base_url(&path).expect("should build warpx-local URL");
    assert!(base.starts_with("warpx-local://local/tmp/dir%20with%20spaces/"));

    let with_fragment = format!("{base}#adding-an-agent");
    let (decoded_path, fragment) =
        local_path_and_fragment_from_warpx_url(&with_fragment).expect("should parse back");
    assert_eq!(decoded_path, path);
    assert_eq!(fragment.as_deref(), Some("adding-an-agent"));
}

#[test]
fn allowed_root_prefers_enclosing_git_repo_root() {
    let dir = tempfile::tempdir().unwrap();
    let repo_root = dir.path().join("repo");
    let docs_dir = repo_root.join("docs");
    std::fs::create_dir_all(repo_root.join(".git")).unwrap();
    std::fs::create_dir_all(&docs_dir).unwrap();
    let doc = docs_dir.join("style-spec.md");
    std::fs::write(&doc, "# Style").unwrap();

    let allowed = allowed_root_for_local_markdown(&doc).expect("should resolve allowed root");
    assert_eq!(allowed, repo_root);

    let non_git = Path::new("/tmp/standalone/README.md");
    let fallback = allowed_root_for_local_markdown(non_git).expect("should fall back to parent");
    assert_eq!(fallback, PathBuf::from("/tmp/standalone"));
}
