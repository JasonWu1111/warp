use std::path::{Path, PathBuf};

use super::*;

fn sample_theme(is_dark: bool) -> MarkdownThemeColors {
    MarkdownThemeColors {
        bg: if is_dark { "#0d1117" } else { "#ffffff" }.to_owned(),
        surface: if is_dark { "#161b22" } else { "#f6f8fa" }.to_owned(),
        surface_alt: if is_dark { "#21262d" } else { "#eaeef2" }.to_owned(),
        fg: if is_dark { "#e6edf3" } else { "#24292f" }.to_owned(),
        muted: if is_dark { "#8b949e" } else { "#57606a" }.to_owned(),
        border: "rgba(128, 128, 128, 0.300)".to_owned(),
        accent: "#38bdf8".to_owned(),
        code_bg: if is_dark { "#161b22" } else { "#f6f8fa" }.to_owned(),
        is_dark,
    }
}

#[test]
fn formats_image_file_sizes_compactly() {
    assert_eq!(format_image_file_size(0), "0 B");
    assert_eq!(format_image_file_size(512), "512 B");
    assert_eq!(format_image_file_size(1_536), "1.5 KB");
    assert_eq!(format_image_file_size(2 * 1024 * 1024), "2.0 MB");
}

#[test]
fn image_format_label_uppercases_extension() {
    assert_eq!(image_format_label(Path::new("/tmp/shot.png")), "PNG");
    assert_eq!(image_format_label(Path::new("/tmp/icon.Svg")), "SVG");
    assert_eq!(image_format_label(Path::new("/tmp/noext")), "IMAGE");
}

#[test]
fn allowed_root_for_local_image_is_parent_directory() {
    let root = allowed_root_for_local_image(Path::new("/tmp/screenshots/demo.png"));
    assert_eq!(root, Some(PathBuf::from("/tmp/screenshots")));
}

#[test]
fn render_image_preview_document_escapes_html_and_adds_cache_buster() {
    let html = render_image_preview_document(
        "warpx-local://local/tmp/shot%201.png",
        "shot <1> & \"demo\".png",
        "PNG",
        Some(2048),
        3,
        &sample_theme(true),
    );

    assert!(html.contains("src=\"warpx-local://local/tmp/shot%201.png?v=3\""));
    assert!(html.contains("<title>shot &lt;1&gt; &amp; &quot;demo&quot;.png</title>"));
    assert!(html.contains(">PNG<"));
    assert!(html.contains(">2.0 KB<"));
    assert!(html.contains("color-scheme: dark;"));
    assert!(html.contains("data-backdrop=\"checker\""));
}

#[test]
fn render_video_preview_document_escapes_html_and_configures_controls() {
    let html = render_video_preview_document(
        "warpx-local://local/tmp/demo%20clip.mp4",
        "demo <clip>.mp4",
        "MP4",
        Some(5 * 1024 * 1024),
        2,
        &sample_theme(false),
    );

    assert!(html.contains("<video id=\"preview-video\" src=\"warpx-local://local/tmp/demo%20clip.mp4?v=2\" controls playsinline preload=\"metadata\">"));
    assert!(html.contains("<title>demo &lt;clip&gt;.mp4</title>"));
    assert!(html.contains(">MP4<"));
    assert!(html.contains(">5.0 MB<"));
    assert!(html.contains("color-scheme: light;"));
}
