use std::path::PathBuf;

use super::*;
use crate::themes::theme::CustomTheme;
use crate::user_config;

fn custom(path: PathBuf) -> ThemeKind {
    ThemeKind::Custom(CustomTheme::new("Custom".to_string(), path))
}

fn custom_base16(path: PathBuf) -> ThemeKind {
    ThemeKind::CustomBase16(CustomTheme::new("Base16 Custom".to_string(), path))
}

#[test]
fn theme_kind_syncs_custom_theme_under_theme_root() {
    let setting = Theme::new(Some(custom(user_config::themes_dir().join("custom.yml"))));

    assert!(setting.current_value_is_syncable());
}

#[test]
fn theme_kind_does_not_sync_custom_theme_outside_theme_root() {
    let setting = Theme::new(Some(custom(std::env::temp_dir().join("custom.yml"))));

    assert!(!setting.current_value_is_syncable());
}

#[test]
fn theme_kind_syncs_custom_base16_theme_under_theme_root() {
    let setting = Theme::new(Some(custom_base16(
        user_config::themes_dir().join("base16/custom.yml"),
    )));

    assert!(setting.current_value_is_syncable());
}

#[test]
fn selected_system_themes_sync_when_custom_paths_are_under_theme_root() {
    let setting = SystemThemes::new(Some(SelectedSystemThemes {
        light: custom(user_config::themes_dir().join("light.yml")),
        dark: custom_base16(user_config::themes_dir().join("dark.yml")),
    }));

    assert!(setting.current_value_is_syncable());
}

#[test]
fn selected_system_themes_do_not_sync_when_any_custom_path_is_outside_theme_root() {
    let setting = SystemThemes::new(Some(SelectedSystemThemes {
        light: custom(user_config::themes_dir().join("light.yml")),
        dark: custom(std::env::temp_dir().join("dark.yml")),
    }));

    assert!(!setting.current_value_is_syncable());
}

#[test]
fn built_in_theme_settings_remain_syncable() {
    let theme = Theme::new(Some(ThemeKind::Dark));
    let system_themes = SystemThemes::new(Some(SelectedSystemThemes {
        light: ThemeKind::Light,
        dark: ThemeKind::Dark,
    }));

    assert!(theme.current_value_is_syncable());
    assert!(system_themes.current_value_is_syncable());
}

#[test]
fn custom_background_image_settings_are_local_only() {
    assert_eq!(
        CustomBackgroundImagePath::sync_to_cloud(),
        SyncToCloud::Never
    );
    assert_eq!(
        CustomBackgroundImageOpacity::sync_to_cloud(),
        SyncToCloud::Never
    );
    assert_eq!(CustomBackgroundImageOpacity::default_value(), 30);
}

#[test]
fn custom_background_image_opacity_clamps_out_of_range_values() {
    let setting = CustomBackgroundImageOpacity::new(None);
    assert_eq!(setting.validate(0), 0);
    assert_eq!(setting.validate(45), 45);
    assert_eq!(setting.validate(100), 100);
    assert_eq!(setting.validate(250), 100);
}

#[test]
fn custom_background_image_display_name_strips_managed_prefix() {
    assert_eq!(
        custom_background_image_display_name("custom_background_1795923456789_cyberpunk_city.png"),
        "cyberpunk_city.png"
    );
    assert_eq!(
        custom_background_image_display_name("custom_background_1795923456789.png"),
        "custom_background_1795923456789.png"
    );
    assert_eq!(
        custom_background_image_display_name("/Users/alice/Pictures/skyline.webp"),
        "skyline.webp"
    );
}

#[cfg(feature = "local_fs")]
#[test]
fn copy_and_remove_managed_custom_background_image() {
    let temp_dir = tempfile::tempdir().expect("tempdir should be created");
    let source_path = temp_dir.path().join("My Wallpaper (1).PNG");
    let themes_dir = temp_dir.path().join("themes");

    let img = image::RgbaImage::new(2, 2);
    img.save(&source_path).expect("sample PNG should be saved");

    let managed_name = copy_custom_background_image_to_dir(&source_path, &themes_dir)
        .expect("valid PNG should copy cleanly");
    assert!(managed_name.starts_with(CUSTOM_BACKGROUND_IMAGE_PREFIX));
    assert!(managed_name.ends_with(".png"));
    assert!(themes_dir.join(&managed_name).is_file());

    let loaded = custom_background_image_in_dir(&managed_name, 65, &themes_dir)
        .expect("copied image should resolve");
    assert_eq!(loaded.opacity, 65);
    match &loaded.source {
        AssetSource::LocalFile {
            path,
            content_version,
        } => {
            assert_eq!(PathBuf::from(path), themes_dir.join(&managed_name));
            assert!(content_version.is_some());
        }
        other => panic!("expected LocalFile asset source, got {other:?}"),
    }

    // Applying onto a theme preserves its palette while setting the background image.
    let base_theme = crate::themes::default_themes::dark_theme();
    let overlaid = base_theme
        .clone()
        .with_background_image(Some(loaded.clone()));
    assert_eq!(overlaid.background_image(), Some(loaded));
    assert_eq!(overlaid.foreground(), base_theme.foreground());
    assert_eq!(overlaid.background(), base_theme.background());

    // Removing the managed copy deletes only our managed file, leaving user files intact.
    let user_file = themes_dir.join("user_owned.png");
    std::fs::copy(&source_path, &user_file).expect("user file should copy");
    remove_managed_custom_background_image_in_dir("user_owned.png", &themes_dir);
    assert!(user_file.is_file());

    remove_managed_custom_background_image_in_dir(&managed_name, &themes_dir);
    assert!(!themes_dir.join(&managed_name).exists());
    assert!(custom_background_image_in_dir(&managed_name, 65, &themes_dir).is_none());
}

#[cfg(feature = "local_fs")]
#[test]
fn copy_custom_background_image_rejects_unsupported_and_corrupt_files() {
    let temp_dir = tempfile::tempdir().expect("tempdir should be created");
    let themes_dir = temp_dir.path().join("themes");

    let text_file = temp_dir.path().join("notes.txt");
    std::fs::write(&text_file, b"hello").expect("text file should write");
    assert!(copy_custom_background_image_to_dir(&text_file, &themes_dir).is_err());

    let corrupt_png = temp_dir.path().join("broken.png");
    std::fs::write(&corrupt_png, b"not a real png").expect("corrupt file should write");
    assert!(copy_custom_background_image_to_dir(&corrupt_png, &themes_dir).is_err());
}
