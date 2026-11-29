use std::path::{Path, PathBuf};

use settings::macros::define_settings_group;
use settings::{RespectUserSyncSetting, Setting, SupportedPlatforms, SyncToCloud};
use warp_core::ui::theme::{Image, WarpTheme};
use warpui::AppContext;
use warpui::assets::asset_cache::AssetSource;
use warpui::platform::SystemTheme;

use crate::themes::theme::{RespectSystemTheme, SelectedSystemThemes, ThemeKind};
use crate::user_config;

/// Filename prefix for background images copied into [`user_config::themes_dir`].
pub const CUSTOM_BACKGROUND_IMAGE_PREFIX: &str = "custom_background_";

const SUPPORTED_BACKGROUND_IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "gif"];
const MAX_MANAGED_STEM_CHARS: usize = 48;

// Settings group for themes related settings.
// Note that we store just the information needed to derive the current
// theme state, which boils down to:
// ThemeKind: the theme to use when the system theme is off.
// UseSystemTheme: whether to respect the system theme.
// SelectedSystemThemes: the themes to use when the system theme is on.
// CustomBackgroundImagePath / CustomBackgroundImageOpacity: optional user-uploaded
// background image overlaid on whichever theme is active.
define_settings_group!(ThemeSettings, settings: [
    theme_kind: Theme {
        type: ThemeKind,
        // Note that for new users, we now override this default value in SettingsInitializer
        // to set the default theme to Phenomenon.
        default: ThemeKind::default(),
        supported_platforms: SupportedPlatforms::ALL,
        sync_to_cloud: SyncToCloud::Globally(RespectUserSyncSetting::Yes),
        surface: settings::SettingSurfaces::GUI,
        private: false,
        toml_path: "appearance.themes.theme",
        max_table_depth: 0,
        description: "The color theme.",
    },
    use_system_theme: UseSystemTheme {
        type: bool,
        default: false,
        supported_platforms: SupportedPlatforms::ALL,
        sync_to_cloud: SyncToCloud::Globally(RespectUserSyncSetting::Yes),
        surface: settings::SettingSurfaces::GUI,
        private: false,
        storage_key: "SystemTheme",
        toml_path: "appearance.themes.system_theme",
        description: "Whether to match the system light/dark theme.",
    },
    selected_system_themes: SystemThemes {
        type: SelectedSystemThemes,
        default: SelectedSystemThemes::default(),
        supported_platforms: SupportedPlatforms::ALL,
        sync_to_cloud: SyncToCloud::Globally(RespectUserSyncSetting::Yes),
        surface: settings::SettingSurfaces::GUI,
        private: false,
        storage_key: "SelectedSystemThemes",
        toml_path: "appearance.themes.selected_system_themes",
        max_table_depth: 0,
        description: "The themes to use for system light and dark modes.",
    },
    custom_background_image_path: CustomBackgroundImagePath {
        type: Option<String>,
        default: None,
        supported_platforms: SupportedPlatforms::DESKTOP,
        sync_to_cloud: SyncToCloud::Never,
        surface: settings::SettingSurfaces::GUI,
        private: false,
        toml_path: "appearance.themes.custom_background_image_path",
        description: "Path to a custom background image overlaid on the active theme.",
    },
    custom_background_image_opacity: CustomBackgroundImageOpacity {
        type: u8,
        default: 30,
        supported_platforms: SupportedPlatforms::DESKTOP,
        sync_to_cloud: SyncToCloud::Never,
        surface: settings::SettingSurfaces::GUI,
        private: false,
        toml_path: "appearance.themes.custom_background_image_opacity",
        description: "Opacity of the custom background image, from 0 to 100 percent.",
    },
]);

impl CustomBackgroundImageOpacity {
    pub const MIN: u8 = 0;
    pub const MAX: u8 = 100;

    fn validate(&self, new_value: u8) -> u8 {
        new_value.clamp(Self::MIN, Self::MAX)
    }
}

impl Theme {
    fn current_value_is_syncable(&self) -> bool {
        self.value().is_custom_theme_reference_syncable()
    }
}

impl SystemThemes {
    fn current_value_is_syncable(&self) -> bool {
        let selected = self.value();
        selected.light.is_custom_theme_reference_syncable()
            && selected.dark.is_custom_theme_reference_syncable()
    }
}

/// Resolves a stored custom background image path to an absolute filesystem path.
pub fn resolve_custom_background_image_path(stored_path: &str) -> PathBuf {
    resolve_custom_background_image_path_in_dir(stored_path, &user_config::themes_dir())
}

fn resolve_custom_background_image_path_in_dir(stored_path: &str, themes_dir: &Path) -> PathBuf {
    let raw = PathBuf::from(stored_path);
    let expanded = if let Ok(stripped) = raw.strip_prefix("~") {
        dirs::home_dir()
            .map(|home| home.join(stripped))
            .unwrap_or(raw)
    } else {
        raw
    };
    if expanded.is_absolute() {
        expanded
    } else {
        themes_dir.join(expanded)
    }
}

/// Formats a stored custom background image path as a short filename for display.
pub fn custom_background_image_display_name(stored_path: &str) -> String {
    let file_name = Path::new(stored_path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(stored_path);

    if let Some(rest) = file_name.strip_prefix(CUSTOM_BACKGROUND_IMAGE_PREFIX)
        && let Some((ts, original)) = rest.split_once('_')
        && !ts.is_empty()
        && ts.chars().all(|c| c.is_ascii_digit())
        && !original.is_empty()
    {
        return original.to_string();
    }

    file_name.to_string()
}

/// Builds the active custom background [`Image`] override if configured and present on disk.
///
/// Reads filesystem metadata to populate `content_version`; call when resolving themes on settings
/// changes or startup, not on per-frame render paths.
pub fn custom_background_image(theme_settings: &ThemeSettings) -> Option<Image> {
    let stored_path = theme_settings
        .custom_background_image_path
        .value()
        .as_deref()
        .filter(|path| !path.trim().is_empty())?;
    let opacity = *theme_settings.custom_background_image_opacity.value();
    custom_background_image_in_dir(stored_path, opacity, &user_config::themes_dir())
}

fn custom_background_image_in_dir(
    stored_path: &str,
    opacity: u8,
    themes_dir: &Path,
) -> Option<Image> {
    let resolved = resolve_custom_background_image_path_in_dir(stored_path, themes_dir);
    if !resolved.is_file() {
        return None;
    }
    let path = resolved.to_str()?.to_owned();
    let source = AssetSource::LocalFile {
        path,
        content_version: None,
    }
    .with_local_file_content_version();
    Some(Image {
        source,
        opacity: opacity.clamp(
            CustomBackgroundImageOpacity::MIN,
            CustomBackgroundImageOpacity::MAX,
        ),
    })
}

/// Overlays the configured custom background image onto `theme`, preserving its palette.
pub fn apply_custom_background_image(
    theme: WarpTheme,
    theme_settings: &ThemeSettings,
) -> WarpTheme {
    if let Some(image) = custom_background_image(theme_settings) {
        theme.with_background_image(Some(image))
    } else {
        theme
    }
}

/// Copies `source_path` into [`user_config::themes_dir`] under a unique managed filename and
/// returns that relative filename for persistence.
#[cfg(feature = "local_fs")]
pub fn copy_custom_background_image(source_path: &Path) -> anyhow::Result<String> {
    copy_custom_background_image_to_dir(source_path, &user_config::themes_dir())
}

#[cfg(feature = "local_fs")]
pub(crate) fn copy_custom_background_image_to_dir(
    source_path: &Path,
    dest_dir: &Path,
) -> anyhow::Result<String> {
    use std::time::{SystemTime, UNIX_EPOCH};

    use anyhow::{Context, bail};

    let extension = source_path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
        .filter(|ext| SUPPORTED_BACKGROUND_IMAGE_EXTENSIONS.contains(&ext.as_str()));
    let Some(extension) = extension else {
        bail!("Unsupported image format. Please choose a PNG, JPG, WebP, or GIF image.");
    };

    image::ImageReader::open(source_path)
        .with_context(|| format!("Failed to open image {}", source_path.display()))?
        .with_guessed_format()
        .context("Failed to detect image format")?
        .into_dimensions()
        .context("The selected file is not a valid image")?;

    std::fs::create_dir_all(dest_dir)
        .with_context(|| format!("Failed to create themes directory {}", dest_dir.display()))?;

    let timestamp_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();

    let raw_stem = source_path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("wallpaper");
    let sanitized_stem: String = raw_stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(MAX_MANAGED_STEM_CHARS)
        .collect();
    let stem = sanitized_stem.trim_matches('_');
    let file_name = if stem.is_empty() {
        format!("{CUSTOM_BACKGROUND_IMAGE_PREFIX}{timestamp_ms}.{extension}")
    } else {
        format!("{CUSTOM_BACKGROUND_IMAGE_PREFIX}{timestamp_ms}_{stem}.{extension}")
    };

    let dest_path = dest_dir.join(&file_name);
    std::fs::copy(source_path, &dest_path)
        .with_context(|| format!("Failed to copy image to {}", dest_path.display()))?;

    Ok(file_name)
}

/// Removes a previously copied managed custom background image from [`user_config::themes_dir`].
/// User-managed paths outside our managed naming scheme are left untouched.
#[cfg(feature = "local_fs")]
pub fn remove_managed_custom_background_image(stored_path: &str) {
    remove_managed_custom_background_image_in_dir(stored_path, &user_config::themes_dir());
}

#[cfg(feature = "local_fs")]
pub(crate) fn remove_managed_custom_background_image_in_dir(stored_path: &str, themes_dir: &Path) {
    let path = Path::new(stored_path);
    // Only delete plain filenames created by `copy_custom_background_image_to_dir`.
    if path.components().count() != 1 || !stored_path.starts_with(CUSTOM_BACKGROUND_IMAGE_PREFIX) {
        return;
    }
    let full_path = themes_dir.join(path);
    if let Err(err) = std::fs::remove_file(&full_path)
        && err.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!(
            "Failed to remove old custom background image {}: {err}",
            full_path.display()
        );
    }
}

/// Returns a derived value for whether to respect the system theme based on
/// the current theme settings.
pub fn respect_system_theme(theme_settings: &ThemeSettings) -> RespectSystemTheme {
    if *theme_settings.use_system_theme.value() {
        RespectSystemTheme::On(theme_settings.selected_system_themes.value().clone())
    } else {
        RespectSystemTheme::Off
    }
}

/// Returns the current theme kind based on the theme settings and the system theme.
pub fn derived_theme_kind(theme_settings: &ThemeSettings, system_theme: SystemTheme) -> ThemeKind {
    let respect_system_theme = respect_system_theme(theme_settings);
    match respect_system_theme {
        RespectSystemTheme::On(selected_system_themes) => match system_theme {
            SystemTheme::Light => selected_system_themes.light.clone(),
            SystemTheme::Dark => selected_system_themes.dark.clone(),
        },
        RespectSystemTheme::Off => theme_settings.theme_kind.value().clone(),
    }
}

/// Return the current theme kind based on the theme settings and active app context.
pub fn active_theme_kind(theme_settings: &ThemeSettings, app: &AppContext) -> ThemeKind {
    derived_theme_kind(theme_settings, app.system_theme())
}

#[cfg(test)]
#[path = "theme_tests.rs"]
mod tests;
