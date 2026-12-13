use std::collections::BTreeMap;
#[cfg(not(target_family = "wasm"))]
use std::fs;
use std::path::{Path, PathBuf};

#[cfg(not(target_family = "wasm"))]
use anyhow::Context;
use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::types::PinnedItem;

const STORE_VERSION: u32 = 1;
const STORE_FILENAME: &str = "pinned_items.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PinnedItemsStoreFile {
    version: u32,
    #[serde(default)]
    panes: BTreeMap<String, Vec<PinnedItem>>,
}

impl Default for PinnedItemsStoreFile {
    fn default() -> Self {
        Self {
            version: STORE_VERSION,
            panes: BTreeMap::new(),
        }
    }
}

#[cfg(not(target_family = "wasm"))]
pub fn store_file_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .or_else(dirs::home_dir)?;
    Some(home.join(".warp-oss").join(STORE_FILENAME))
}

#[cfg(target_family = "wasm")]
pub fn store_file_path() -> Option<PathBuf> {
    None
}

#[cfg(not(target_family = "wasm"))]
fn read_store(path: &Path) -> PinnedItemsStoreFile {
    let Ok(raw) = fs::read_to_string(path) else {
        return PinnedItemsStoreFile::default();
    };
    match serde_json::from_str::<PinnedItemsStoreFile>(&raw) {
        Ok(store) if store.version == STORE_VERSION => store,
        _ => PinnedItemsStoreFile::default(),
    }
}

#[cfg(not(target_family = "wasm"))]
fn write_store_atomically(path: &Path, store: &PinnedItemsStoreFile) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create pinned items dir {}", parent.display()))?;
    }
    let payload = serde_json::to_vec(store).context("Failed to serialize pinned items store")?;
    let tmp_path = path.with_extension(format!("json.tmp.{}", std::process::id()));
    fs::write(&tmp_path, payload).with_context(|| {
        format!(
            "Failed to write temp pinned items store {}",
            tmp_path.display()
        )
    })?;
    fs::rename(&tmp_path, path)
        .with_context(|| format!("Failed to replace pinned items store {}", path.display()))?;
    Ok(())
}

#[cfg(not(target_family = "wasm"))]
pub fn load_all_panes(path: &Path) -> BTreeMap<String, Vec<PinnedItem>> {
    read_store(path)
        .panes
        .into_iter()
        .filter(|(_, items)| !items.is_empty())
        .collect()
}

#[cfg(target_family = "wasm")]
pub fn load_all_panes(_path: &Path) -> BTreeMap<String, Vec<PinnedItem>> {
    BTreeMap::new()
}

#[cfg(not(target_family = "wasm"))]
pub fn save_pane_items(path: &Path, pane_key: &str, items: &[PinnedItem]) -> Result<()> {
    let mut store = read_store(path);
    if items.is_empty() {
        store.panes.remove(pane_key);
    } else {
        store.panes.insert(pane_key.to_string(), items.to_vec());
    }
    write_store_atomically(path, &store)
}

#[cfg(target_family = "wasm")]
pub fn save_pane_items(_path: &Path, _pane_key: &str, _items: &[PinnedItem]) -> Result<()> {
    Ok(())
}

#[cfg(not(target_family = "wasm"))]
pub fn remove_pane(path: &Path, pane_key: &str) -> Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let mut store = read_store(path);
    if store.panes.remove(pane_key).is_some() {
        write_store_atomically(path, &store)?;
    }
    Ok(())
}

#[cfg(target_family = "wasm")]
pub fn remove_pane(_path: &Path, _pane_key: &str) -> Result<()> {
    Ok(())
}

#[cfg(all(test, not(target_family = "wasm")))]
#[path = "store_tests.rs"]
mod tests;
