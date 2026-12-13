use super::{PinnedItemKind, encode_pane_uuid};

#[test]
fn encode_pane_uuid_formats_lowercase_hex() {
    assert_eq!(encode_pane_uuid(&[0x00, 0xab, 0x0f, 0xff]), "00ab0fff");
}

#[test]
fn normalize_rejects_blank_items_and_cleans_url_labels() {
    assert_eq!(
        PinnedItemKind::Text {
            content: "   \n\t  ".to_string()
        }
        .normalized(),
        None
    );

    assert_eq!(
        PinnedItemKind::Url {
            url: "  https://example.com/docs  ".to_string(),
            label: Some("https://example.com/docs".to_string()),
        }
        .normalized(),
        Some(PinnedItemKind::Url {
            url: "https://example.com/docs".to_string(),
            label: None,
        })
    );

    assert_eq!(
        PinnedItemKind::Url {
            url: "https://example.com/pr/123".to_string(),
            label: Some("  PR   #123  ".to_string()),
        }
        .normalized(),
        Some(PinnedItemKind::Url {
            url: "https://example.com/pr/123".to_string(),
            label: Some("PR #123".to_string()),
        })
    );
}

#[test]
fn display_labels_and_copy_text_match_item_kinds() {
    let text = PinnedItemKind::Text {
        content: "\n  first   line\nsecond line".to_string(),
    };
    assert_eq!(text.display_label(), "first line");
    assert_eq!(text.copy_text(), "\n  first   line\nsecond line");
    assert_eq!(text.text_line_count(), 3);
    assert!(text.is_multiline_or_long());

    let url = PinnedItemKind::Url {
        url: "https://github.com/warpdotdev/warp/".to_string(),
        label: None,
    };
    assert_eq!(url.display_label(), "github.com/warpdotdev/warp");
    assert_eq!(url.copy_text(), "https://github.com/warpdotdev/warp/");
    assert!(url.is_link());

    let file = PinnedItemKind::FilePath {
        path: "/Users/dev/project/src/main.rs".to_string(),
        line: Some(42),
        column: Some(7),
    };
    assert_eq!(file.display_label(), "src/main.rs:42:7");
    assert_eq!(file.copy_text(), "/Users/dev/project/src/main.rs");
    assert_eq!(file.preview_body(), "/Users/dev/project/src/main.rs:42:7");
    assert!(file.is_link());
}
