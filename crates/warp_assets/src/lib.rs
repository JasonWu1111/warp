use std::borrow::Cow;

use anyhow::{Result, anyhow};
use rust_embed::RustEmbed;
use warpui_core::AssetProvider;

#[derive(Clone, Copy, RustEmbed)]
#[folder = "../../app/assets"]
#[include = "bundled/**"] // Should be kept in sync with BUNDLED_ASSETS_DIR.
#[include = "async/**"] // Should be kept in sync with ASYNC_ASSETS_DIR.
#[cfg_attr(target_family = "wasm", exclude = "async/**")]
// Excludes take precedence.
// Standalone CLI builds (the `oz` tarball) are headless and never render the
// onboarding/theme imagery in `async/`, so we exclude those bytes from the
// embedded asset set to keep the CLI binary small — mirroring the carve-out
// already applied for the WASM target above.
#[cfg_attr(feature = "standalone", exclude = "async/**")]
// Lite builds hide onboarding and marketing modals, so omit `async/png/` artwork while retaining
// `async/jpg/` theme backgrounds.
#[cfg_attr(feature = "lite_assets", exclude = "async/png/**")]
// Page scripts run in the embedded web view, which only the macOS GUI has.
#[cfg_attr(
    any(not(target_os = "macos"), feature = "standalone"),
    exclude = "bundled/js/**"
)]
pub struct Assets;

impl AssetProvider for Assets {
    fn get(&self, path: &str) -> Result<Cow<'_, [u8]>> {
        <Assets as RustEmbed>::get(path)
            .map(|f| f.data)
            .ok_or_else(|| anyhow!("no asset exists at path {}", path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embeds_file_search_icon() {
        assert!(Assets.get("bundled/svg/file-search.svg").is_ok());
    }

    #[test]
    fn embeds_trae_icon() {
        assert!(Assets.get("bundled/svg/trae.svg").is_ok());
    }

    #[test]
    fn embeds_warpx_about_logos() {
        assert!(
            Assets
                .get("bundled/svg/warpx-logo-with-light-title.svg")
                .is_ok()
        );
        assert!(
            Assets
                .get("bundled/svg/warpx-logo-with-dark-title.svg")
                .is_ok()
        );
    }

    #[cfg(all(target_os = "macos", not(feature = "standalone")))]
    #[test]
    fn embeds_mermaid_library() {
        assert!(Assets.get("bundled/js/mermaid-11.17.2.min.js").is_ok());
    }

    #[cfg(not(feature = "standalone"))]
    #[test]
    fn embeds_theme_background() {
        assert!(Assets.get("async/jpg/phenomenon_bg.jpg").is_ok());
    }

    #[cfg(feature = "lite_assets")]
    #[test]
    fn excludes_async_pngs_in_lite_assets_mode() {
        assert!(Assets.get("async/png/Trial-Image.png").is_err());
        assert!(
            Assets
                .get("async/png/onboarding/onboarding_bg.png")
                .is_err()
        );
    }

    #[cfg(not(any(feature = "lite_assets", feature = "standalone")))]
    #[test]
    fn embeds_async_pngs_by_default() {
        assert!(Assets.get("async/png/Trial-Image.png").is_ok());
    }
}
