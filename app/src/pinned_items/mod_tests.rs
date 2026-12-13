use tempfile::tempdir;
use warpui::App;

use super::{PinInsertResult, PinnedItemKind, PinnedItemsModel};

#[test]
fn pin_dedupe_remove_clear_and_restore_across_restart() {
    let dir = tempdir().expect("tempdir");
    let store_path = dir.path().join("pinned_items.json");
    let store_path_clone = store_path.clone();

    App::test((), |mut app| async move {
        let model =
            app.add_singleton_model(|_| PinnedItemsModel::new_with_path(Some(store_path_clone)));

        let text_kind = PinnedItemKind::Text {
            content: "important command output".to_string(),
        };
        let url_kind = PinnedItemKind::Url {
            url: "https://example.com/pr/42".to_string(),
            label: Some("PR #42".to_string()),
        };

        let first_id = model.update(&mut app, |m, ctx| {
            assert_eq!(
                m.pin_item(
                    "pane-a",
                    PinnedItemKind::Text {
                        content: "   ".to_string()
                    },
                    ctx
                ),
                PinInsertResult::Empty
            );

            match m.pin_item("pane-a", text_kind.clone(), ctx) {
                PinInsertResult::Pinned(item) => item.id,
                other => panic!("expected Pinned, got {other:?}"),
            }
        });

        model.update(&mut app, |m, ctx| {
            assert_eq!(
                m.pin_item("pane-a", text_kind.clone(), ctx),
                PinInsertResult::AlreadyPinned(first_id.clone())
            );
            assert!(matches!(
                m.pin_item("pane-a", url_kind.clone(), ctx),
                PinInsertResult::Pinned(_)
            ));
            assert!(matches!(
                m.pin_item(
                    "pane-b",
                    PinnedItemKind::FilePath {
                        path: "/tmp/file.rs".to_string(),
                        line: Some(10),
                        column: None,
                    },
                    ctx
                ),
                PinInsertResult::Pinned(_)
            ));
        });

        // Simulate restart by loading a fresh model from the same disk store.
        let reloaded = PinnedItemsModel::new_with_path(Some(store_path.clone()));
        assert_eq!(reloaded.items_for("pane-a").len(), 2);
        assert_eq!(reloaded.items_for("pane-b").len(), 1);

        // Delete one item from pane-a and verify disk reflects it.
        model.update(&mut app, |m, ctx| {
            assert!(m.remove_item("pane-a", &first_id, ctx));
            assert!(!m.remove_item("pane-a", &first_id, ctx));
        });
        let reloaded = PinnedItemsModel::new_with_path(Some(store_path.clone()));
        assert_eq!(reloaded.items_for("pane-a").len(), 1);
        assert_eq!(reloaded.items_for("pane-a")[0].kind, url_kind);

        // Clear pane-a and close pane-b.
        model.update(&mut app, |m, ctx| {
            assert_eq!(m.clear_pane("pane-a", ctx), 1);
            assert_eq!(m.clear_pane("pane-a", ctx), 0);
            m.remove_closed_pane("pane-b", ctx);
        });
        let reloaded = PinnedItemsModel::new_with_path(Some(store_path));
        assert!(reloaded.items_for("pane-a").is_empty());
        assert!(reloaded.items_for("pane-b").is_empty());
    });
}
