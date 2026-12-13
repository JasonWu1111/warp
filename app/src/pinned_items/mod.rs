mod bar_view;
pub mod store;
pub mod types;

use std::collections::HashMap;
use std::path::PathBuf;

use warpui::{Entity, ModelContext, SingletonEntity};

pub use bar_view::{PinnedItemsBarEvent, PinnedItemsBarView};
pub use types::{PinInsertResult, PinnedItem, PinnedItemKind, encode_pane_uuid};

#[derive(Debug, Clone)]
pub enum PinnedItemsModelEvent {
    Changed { pane_key: String },
}

/// Global registry of pinned terminal items keyed by persistent pane session UUID hex.
pub struct PinnedItemsModel {
    store_path: Option<PathBuf>,
    panes: HashMap<String, Vec<PinnedItem>>,
}

impl Entity for PinnedItemsModel {
    type Event = PinnedItemsModelEvent;
}

impl SingletonEntity for PinnedItemsModel {}

impl PinnedItemsModel {
    pub fn new(_ctx: &mut ModelContext<Self>) -> Self {
        Self::new_with_path(store::store_file_path())
    }

    pub fn new_with_path(store_path: Option<PathBuf>) -> Self {
        let panes = store_path
            .as_deref()
            .map(store::load_all_panes)
            .unwrap_or_default()
            .into_iter()
            .collect();
        Self { store_path, panes }
    }

    pub fn items_for(&self, pane_key: &str) -> &[PinnedItem] {
        self.panes
            .get(pane_key)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub fn pin_item(
        &mut self,
        pane_key: &str,
        kind: PinnedItemKind,
        ctx: &mut ModelContext<Self>,
    ) -> PinInsertResult {
        let Some(kind) = kind.normalized() else {
            return PinInsertResult::Empty;
        };

        let items = self.panes.entry(pane_key.to_string()).or_default();
        if let Some(existing) = items.iter().find(|item| item.kind == kind) {
            return PinInsertResult::AlreadyPinned(existing.id.clone());
        }

        let item = PinnedItem::new(kind);
        items.push(item.clone());
        self.persist_pane(pane_key);
        ctx.emit(PinnedItemsModelEvent::Changed {
            pane_key: pane_key.to_string(),
        });
        ctx.notify();
        PinInsertResult::Pinned(item)
    }

    pub fn remove_item(
        &mut self,
        pane_key: &str,
        item_id: &str,
        ctx: &mut ModelContext<Self>,
    ) -> bool {
        let Some(items) = self.panes.get_mut(pane_key) else {
            return false;
        };
        let prev_len = items.len();
        items.retain(|item| item.id != item_id);
        if items.len() == prev_len {
            return false;
        }
        if items.is_empty() {
            self.panes.remove(pane_key);
        }
        self.persist_pane(pane_key);
        ctx.emit(PinnedItemsModelEvent::Changed {
            pane_key: pane_key.to_string(),
        });
        ctx.notify();
        true
    }

    pub fn clear_pane(&mut self, pane_key: &str, ctx: &mut ModelContext<Self>) -> usize {
        let removed = self.panes.remove(pane_key).map_or(0, |items| items.len());
        if removed == 0 {
            return 0;
        }
        self.persist_pane(pane_key);
        ctx.emit(PinnedItemsModelEvent::Changed {
            pane_key: pane_key.to_string(),
        });
        ctx.notify();
        removed
    }

    pub fn remove_closed_pane(&mut self, pane_key: &str, ctx: &mut ModelContext<Self>) {
        let had_items = self.panes.remove(pane_key).is_some();
        if let Some(path) = self.store_path.as_deref()
            && let Err(err) = store::remove_pane(path, pane_key)
        {
            log::warn!("Failed to remove closed pane pinned items for {pane_key}: {err}");
        }
        if had_items {
            ctx.emit(PinnedItemsModelEvent::Changed {
                pane_key: pane_key.to_string(),
            });
            ctx.notify();
        }
    }

    fn persist_pane(&self, pane_key: &str) {
        let Some(path) = self.store_path.as_deref() else {
            return;
        };
        let items = self.items_for(pane_key);
        if let Err(err) = store::save_pane_items(path, pane_key, items) {
            log::warn!("Failed to persist pinned items for pane {pane_key}: {err}");
        }
    }
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;
