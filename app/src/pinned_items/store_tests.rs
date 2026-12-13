use tempfile::tempdir;

use super::{load_all_panes, remove_pane, save_pane_items};
use crate::pinned_items::types::{PinnedItem, PinnedItemKind};

#[test]
fn round_trips_multiple_panes_and_cleans_up_empty_or_removed_panes() {
    let dir = tempdir().expect("tempdir");
    let path = dir.path().join("pinned_items.json");

    let item_a = PinnedItem::new(PinnedItemKind::Text {
        content: "TODO: verify migration".to_string(),
    });
    let item_b = PinnedItem::new(PinnedItemKind::Url {
        url: "https://example.com/issue/1".to_string(),
        label: Some("Issue #1".to_string()),
    });
    let item_c = PinnedItem::new(PinnedItemKind::FilePath {
        path: "/tmp/demo.rs".to_string(),
        line: Some(12),
        column: None,
    });

    save_pane_items(&path, "pane-1", &[item_a.clone(), item_b.clone()]).expect("save pane-1");
    save_pane_items(&path, "pane-2", std::slice::from_ref(&item_c)).expect("save pane-2");

    let loaded = load_all_panes(&path);
    assert_eq!(loaded.len(), 2);
    assert_eq!(loaded.get("pane-1"), Some(&vec![item_a, item_b]));
    assert_eq!(loaded.get("pane-2"), Some(&vec![item_c]));

    save_pane_items(&path, "pane-1", &[]).expect("clear pane-1");
    let loaded = load_all_panes(&path);
    assert!(!loaded.contains_key("pane-1"));
    assert!(loaded.contains_key("pane-2"));

    remove_pane(&path, "pane-2").expect("remove pane-2");
    let loaded = load_all_panes(&path);
    assert!(loaded.is_empty());
}
