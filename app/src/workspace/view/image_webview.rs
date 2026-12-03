use std::path::{Path, PathBuf};

use dunce::canonicalize;

use crate::workspace::view::markdown_webview::MarkdownThemeColors;

/// Returns the parent directory of `path` to bound `WarpLocalSchemeHandler` read access
/// strictly to the image's containing folder.
pub fn allowed_root_for_local_image(path: &Path) -> Option<PathBuf> {
    let abs_path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        canonicalize(path)
            .or_else(|_| std::env::current_dir().map(|cwd| cwd.join(path)))
            .ok()?
    };
    abs_path.parent().map(Path::to_path_buf)
}

/// Returns an uppercase short format badge (e.g. `PNG`, `SVG`, `WEBP`) for `path`.
pub fn image_format_label(path: &Path) -> String {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_uppercase())
        .filter(|ext| !ext.is_empty())
        .unwrap_or_else(|| "IMAGE".to_owned())
}

/// Formats a byte count into a compact human-readable file size label.
pub fn format_image_file_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;

    let size = bytes as f64;
    if size < KB {
        format!("{bytes} B")
    } else if size < MB {
        format!("{:.1} KB", size / KB)
    } else if size < GB {
        format!("{:.1} MB", size / MB)
    } else {
        format!("{:.2} GB", size / GB)
    }
}

/// Renders a themed, interactive HTML document for previewing a local image inside `WKWebView`.
/// The image is referenced via `warpx-local://` with a cache-busting `reload_generation` query
/// parameter so Reload reflects overwritten files on disk immediately without temp files.
pub fn render_image_preview_document(
    image_url: &str,
    title: &str,
    format_label: &str,
    file_size_bytes: Option<u64>,
    reload_generation: u64,
    theme: &MarkdownThemeColors,
) -> String {
    let escaped_title = escape_html(title);
    let escaped_format = escape_html(format_label);
    let src_with_cache_bust = if image_url.contains('?') {
        format!("{image_url}&v={reload_generation}")
    } else {
        format!("{image_url}?v={reload_generation}")
    };
    let escaped_src = escape_html(&src_with_cache_bust);
    let size_text = file_size_bytes
        .map(format_image_file_size)
        .unwrap_or_default();
    let escaped_size = escape_html(&size_text);
    let color_scheme = if theme.is_dark { "dark" } else { "light" };
    let checker_a = if theme.is_dark { "#1c1f26" } else { "#eceff4" };
    let checker_b = if theme.is_dark { "#252932" } else { "#dfe4ec" };
    let hud_bg = if theme.is_dark {
        "rgba(24, 27, 34, 0.88)"
    } else {
        "rgba(255, 255, 255, 0.90)"
    };
    let btn_hover = if theme.is_dark {
        "rgba(255, 255, 255, 0.10)"
    } else {
        "rgba(0, 0, 0, 0.07)"
    };

    format!(
        r##"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>{escaped_title}</title>
<style>
  :root {{
    color-scheme: {color_scheme};
    --bg: {bg};
    --surface: {surface};
    --fg: {fg};
    --muted: {muted};
    --border: {border};
    --accent: {accent};
    --hud-bg: {hud_bg};
    --btn-hover: {btn_hover};
    --checker-a: {checker_a};
    --checker-b: {checker_b};
  }}
  * {{ box-sizing: border-box; }}
  html, body {{
    margin: 0;
    padding: 0;
    width: 100%;
    height: 100%;
    overflow: hidden;
    background: var(--bg);
    color: var(--fg);
    font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", "Segoe UI", sans-serif;
    user-select: none;
    -webkit-user-select: none;
  }}
  #stage {{
    position: fixed;
    inset: 0;
    overflow: auto;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 24px 24px 72px;
    background-color: var(--bg);
    cursor: default;
  }}
  #stage.zoomed {{
    align-items: flex-start;
    justify-content: flex-start;
    cursor: grab;
  }}
  #stage.panning {{
    cursor: grabbing;
  }}
  #frame {{
    position: relative;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    margin: auto;
    border-radius: 6px;
    box-shadow: 0 4px 20px rgba(0, 0, 0, 0.22);
    border: 1px solid var(--border);
    overflow: hidden;
    max-width: 100%;
    max-height: 100%;
    transition: background-color 120ms ease;
  }}
  #stage.zoomed #frame {{
    max-width: none;
    max-height: none;
  }}
  #frame[data-backdrop="checker"] {{
    background-color: var(--checker-a);
    background-image:
      linear-gradient(45deg, var(--checker-b) 25%, transparent 25%),
      linear-gradient(-45deg, var(--checker-b) 25%, transparent 25%),
      linear-gradient(45deg, transparent 75%, var(--checker-b) 75%),
      linear-gradient(-45deg, transparent 75%, var(--checker-b) 75%);
    background-size: 16px 16px;
    background-position: 0 0, 0 8px, 8px -8px, -8px 0;
  }}
  #frame[data-backdrop="dark"] {{
    background: #0d1117;
  }}
  #frame[data-backdrop="light"] {{
    background: #ffffff;
  }}
  #preview-img {{
    display: block;
    max-width: calc(100vw - 50px);
    max-height: calc(100vh - 98px);
    width: auto;
    height: auto;
    object-fit: contain;
    -webkit-user-drag: none;
  }}
  #stage.zoomed #preview-img {{
    max-width: none;
    max-height: none;
  }}
  #preview-img.pixelated {{
    image-rendering: pixelated;
  }}
  #error-card {{
    display: none;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    max-width: 380px;
    padding: 20px 24px;
    border-radius: 10px;
    background: var(--surface);
    border: 1px solid var(--border);
    text-align: center;
  }}
  #error-card.show {{
    display: flex;
  }}
  #error-card .err-title {{
    font-size: 14px;
    font-weight: 600;
  }}
  #error-card .err-desc {{
    font-size: 12px;
    color: var(--muted);
    word-break: break-all;
  }}
  .hud {{
    position: fixed;
    left: 50%;
    bottom: 16px;
    transform: translateX(-50%);
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 5px 10px;
    border-radius: 999px;
    background: var(--hud-bg);
    border: 1px solid var(--border);
    backdrop-filter: blur(12px);
    -webkit-backdrop-filter: blur(12px);
    box-shadow: 0 6px 24px rgba(0, 0, 0, 0.24);
    font-size: 12px;
    color: var(--fg);
    max-width: calc(100vw - 24px);
    white-space: nowrap;
  }}
  .badge {{
    font-size: 10px;
    font-weight: 600;
    letter-spacing: 0.04em;
    padding: 2px 6px;
    border-radius: 5px;
    background: var(--surface);
    border: 1px solid var(--border);
    color: var(--muted);
  }}
  .meta {{
    color: var(--muted);
    font-variant-numeric: tabular-nums;
    font-size: 11.5px;
  }}
  .sep {{
    width: 1px;
    height: 14px;
    background: var(--border);
    margin: 0 2px;
  }}
  .hud button {{
    appearance: none;
    border: none;
    background: transparent;
    color: var(--fg);
    font: inherit;
    font-size: 12px;
    font-weight: 500;
    height: 24px;
    min-width: 24px;
    padding: 0 6px;
    border-radius: 6px;
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }}
  .hud button:hover {{
    background: var(--btn-hover);
  }}
  .hud button.active {{
    color: var(--accent);
    background: var(--btn-hover);
  }}
  #zoom-label {{
    min-width: 44px;
    text-align: center;
    font-variant-numeric: tabular-nums;
    font-size: 11.5px;
    color: var(--fg);
  }}
</style>
</head>
<body>
  <div id="stage">
    <div id="frame" data-backdrop="checker">
      <img id="preview-img" src="{escaped_src}" alt="{escaped_title}" />
    </div>
    <div id="error-card">
      <div class="err-title">Unable to preview image</div>
      <div class="err-desc">{escaped_title}</div>
    </div>
  </div>

  <div class="hud" id="hud">
    <span class="badge">{escaped_format}</span>
    <span class="meta" id="dim-label"></span>
    <span class="meta" id="size-label">{escaped_size}</span>
    <span class="sep"></span>
    <button id="btn-out" title="Zoom out (-)">−</button>
    <span id="zoom-label">Fit</span>
    <button id="btn-in" title="Zoom in (+)">+</button>
    <button id="btn-fit" class="active" title="Fit to window (0)">Fit</button>
    <button id="btn-actual" title="Actual size 100% (1)">1:1</button>
    <span class="sep"></span>
    <button id="btn-backdrop" title="Cycle background: Checker / Dark / Light (B)">Grid</button>
  </div>

<script>
  const stage = document.getElementById('stage');
  const frame = document.getElementById('frame');
  const img = document.getElementById('preview-img');
  const errCard = document.getElementById('error-card');
  const dimLabel = document.getElementById('dim-label');
  const sizeLabel = document.getElementById('size-label');
  const zoomLabel = document.getElementById('zoom-label');
  const btnFit = document.getElementById('btn-fit');
  const btnActual = document.getElementById('btn-actual');
  const btnBackdrop = document.getElementById('btn-backdrop');

  if (!sizeLabel.textContent.trim()) {{
    sizeLabel.style.display = 'none';
  }}

  const BACKDROPS = [
    {{ id: 'checker', label: 'Grid' }},
    {{ id: 'dark', label: 'Dark' }},
    {{ id: 'light', label: 'Light' }},
  ];
  let backdropIdx = 0;
  let mode = 'fit';
  let scale = 1.0;
  let natW = 0;
  let natH = 0;

  function computeFitScale() {{
    if (!natW || !natH) return 1.0;
    const availW = Math.max(80, window.innerWidth - 50);
    const availH = Math.max(80, window.innerHeight - 98);
    return Math.min(1.0, availW / natW, availH / natH);
  }}

  function applyTransform() {{
    if (mode === 'fit') {{
      stage.classList.remove('zoomed');
      img.style.width = '';
      img.style.height = '';
      img.classList.remove('pixelated');
      zoomLabel.textContent = 'Fit';
      btnFit.classList.add('active');
      btnActual.classList.remove('active');
      return;
    }}
    stage.classList.add('zoomed');
    const w = Math.max(1, Math.round(natW * scale));
    const h = Math.max(1, Math.round(natH * scale));
    img.style.width = w + 'px';
    img.style.height = h + 'px';
    const isSmallAsset = natW > 0 && natH > 0 && Math.max(natW, natH) <= 128;
    img.classList.toggle('pixelated', isSmallAsset && scale >= 2.0);
    zoomLabel.textContent = Math.round(scale * 100) + '%';
    btnFit.classList.remove('active');
    btnActual.classList.toggle('active', Math.abs(scale - 1.0) < 0.005);
  }}

  function setZoom(nextScale) {{
    if (!natW || !natH) return;
    mode = 'custom';
    scale = Math.max(0.1, Math.min(8.0, nextScale));
    applyTransform();
  }}

  function stepZoom(factor) {{
    const base = mode === 'fit' ? computeFitScale() : scale;
    setZoom(base * factor);
  }}

  function setFit() {{
    mode = 'fit';
    applyTransform();
  }}

  function cycleBackdrop() {{
    backdropIdx = (backdropIdx + 1) % BACKDROPS.length;
    const next = BACKDROPS[backdropIdx];
    frame.setAttribute('data-backdrop', next.id);
    btnBackdrop.textContent = next.label;
  }}

  img.addEventListener('load', () => {{
    natW = img.naturalWidth || img.width || 0;
    natH = img.naturalHeight || img.height || 0;
    if (natW > 0 && natH > 0) {{
      dimLabel.textContent = natW + ' × ' + natH;
    }}
    applyTransform();
  }});

  img.addEventListener('error', () => {{
    frame.style.display = 'none';
    errCard.classList.add('show');
  }});

  document.getElementById('btn-in').addEventListener('click', () => stepZoom(1.25));
  document.getElementById('btn-out').addEventListener('click', () => stepZoom(0.8));
  btnFit.addEventListener('click', setFit);
  btnActual.addEventListener('click', () => setZoom(1.0));
  btnBackdrop.addEventListener('click', cycleBackdrop);

  frame.addEventListener('dblclick', () => {{
    if (mode === 'fit') setZoom(1.0);
    else setFit();
  }});

  stage.addEventListener('wheel', (e) => {{
    if (e.ctrlKey || e.metaKey) {{
      e.preventDefault();
      stepZoom(e.deltaY < 0 ? 1.12 : 0.89);
    }}
  }}, {{ passive: false }});

  let panning = false;
  let panStartX = 0;
  let panStartY = 0;
  let panScrollLeft = 0;
  let panScrollTop = 0;

  stage.addEventListener('mousedown', (e) => {{
    if (mode === 'fit' || e.button !== 0) return;
    panning = true;
    panStartX = e.clientX;
    panStartY = e.clientY;
    panScrollLeft = stage.scrollLeft;
    panScrollTop = stage.scrollTop;
    stage.classList.add('panning');
  }});

  window.addEventListener('mousemove', (e) => {{
    if (!panning) return;
    stage.scrollLeft = panScrollLeft - (e.clientX - panStartX);
    stage.scrollTop = panScrollTop - (e.clientY - panStartY);
  }});

  window.addEventListener('mouseup', () => {{
    if (!panning) return;
    panning = false;
    stage.classList.remove('panning');
  }});

  window.addEventListener('keydown', (e) => {{
    if (e.key === '+' || e.key === '=') {{
      e.preventDefault();
      stepZoom(1.25);
    }} else if (e.key === '-') {{
      e.preventDefault();
      stepZoom(0.8);
    }} else if (e.key === '0') {{
      e.preventDefault();
      setFit();
    }} else if (e.key === '1') {{
      e.preventDefault();
      setZoom(1.0);
    }} else if (e.key === 'b' || e.key === 'B') {{
      e.preventDefault();
      cycleBackdrop();
    }}
  }});
</script>
</body>
</html>"##,
        bg = theme.bg,
        surface = theme.surface,
        fg = theme.fg,
        muted = theme.muted,
        border = theme.border,
        accent = theme.accent,
    )
}

/// Renders a themed, interactive HTML document for previewing a local video inside `WKWebView`.
/// The video is streamed via `warpx-local://` with HTTP `Range` support for instant scrubbing.
pub fn render_video_preview_document(
    video_url: &str,
    title: &str,
    format_label: &str,
    file_size_bytes: Option<u64>,
    reload_generation: u64,
    theme: &MarkdownThemeColors,
) -> String {
    let escaped_title = escape_html(title);
    let escaped_format = escape_html(format_label);
    let src_with_cache_bust = if video_url.contains('?') {
        format!("{video_url}&v={reload_generation}")
    } else {
        format!("{video_url}?v={reload_generation}")
    };
    let escaped_src = escape_html(&src_with_cache_bust);
    let size_text = file_size_bytes
        .map(format_image_file_size)
        .unwrap_or_default();
    let escaped_size = escape_html(&size_text);
    let color_scheme = if theme.is_dark { "dark" } else { "light" };
    let hud_bg = if theme.is_dark {
        "rgba(24, 27, 34, 0.88)"
    } else {
        "rgba(255, 255, 255, 0.90)"
    };
    let btn_hover = if theme.is_dark {
        "rgba(255, 255, 255, 0.10)"
    } else {
        "rgba(0, 0, 0, 0.07)"
    };

    format!(
        r##"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>{escaped_title}</title>
<style>
  :root {{
    color-scheme: {color_scheme};
    --bg: {bg};
    --surface: {surface};
    --fg: {fg};
    --muted: {muted};
    --border: {border};
    --accent: {accent};
    --hud-bg: {hud_bg};
    --btn-hover: {btn_hover};
  }}
  * {{ box-sizing: border-box; }}
  html, body {{
    margin: 0;
    padding: 0;
    width: 100%;
    height: 100%;
    overflow: hidden;
    background: var(--bg);
    color: var(--fg);
    font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", "Segoe UI", sans-serif;
    user-select: none;
    -webkit-user-select: none;
  }}
  #stage {{
    position: fixed;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 20px 20px 72px;
    background: var(--bg);
  }}
  #player-frame {{
    display: inline-flex;
    align-items: center;
    justify-content: center;
    max-width: 100%;
    max-height: 100%;
    border-radius: 10px;
    overflow: hidden;
    background: #000000;
    border: 1px solid var(--border);
    box-shadow: 0 8px 28px rgba(0, 0, 0, 0.30);
  }}
  #preview-video {{
    display: block;
    max-width: calc(100vw - 44px);
    max-height: calc(100vh - 96px);
    width: auto;
    height: auto;
    outline: none;
    background: #000000;
  }}
  #error-card {{
    display: none;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    max-width: 400px;
    padding: 20px 24px;
    border-radius: 10px;
    background: var(--surface);
    border: 1px solid var(--border);
    text-align: center;
  }}
  #error-card.show {{
    display: flex;
  }}
  #error-card .err-title {{
    font-size: 14px;
    font-weight: 600;
  }}
  #error-card .err-desc {{
    font-size: 12px;
    color: var(--muted);
    word-break: break-all;
  }}
  .hud {{
    position: fixed;
    left: 50%;
    bottom: 16px;
    transform: translateX(-50%);
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 5px 10px;
    border-radius: 999px;
    background: var(--hud-bg);
    border: 1px solid var(--border);
    backdrop-filter: blur(12px);
    -webkit-backdrop-filter: blur(12px);
    box-shadow: 0 6px 24px rgba(0, 0, 0, 0.24);
    font-size: 12px;
    color: var(--fg);
    max-width: calc(100vw - 24px);
    white-space: nowrap;
  }}
  .badge {{
    font-size: 10px;
    font-weight: 600;
    letter-spacing: 0.04em;
    padding: 2px 6px;
    border-radius: 5px;
    background: var(--surface);
    border: 1px solid var(--border);
    color: var(--muted);
  }}
  .meta {{
    color: var(--muted);
    font-variant-numeric: tabular-nums;
    font-size: 11.5px;
  }}
  .sep {{
    width: 1px;
    height: 14px;
    background: var(--border);
    margin: 0 2px;
  }}
  .hud button {{
    appearance: none;
    border: none;
    background: transparent;
    color: var(--fg);
    font: inherit;
    font-size: 12px;
    font-weight: 500;
    height: 24px;
    min-width: 24px;
    padding: 0 6px;
    border-radius: 6px;
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }}
  .hud button:hover {{
    background: var(--btn-hover);
  }}
  .hud button.active {{
    color: var(--accent);
    background: var(--btn-hover);
  }}
</style>
</head>
<body>
  <div id="stage">
    <div id="player-frame">
      <video id="preview-video" src="{escaped_src}" controls playsinline preload="metadata"></video>
    </div>
    <div id="error-card">
      <div class="err-title">Unable to play video in drawer</div>
      <div class="err-desc">{escaped_title} — try opening in QuickTime / system player from the top-right button.</div>
    </div>
  </div>

  <div class="hud" id="hud">
    <span class="badge">{escaped_format}</span>
    <span class="meta" id="dim-label"></span>
    <span class="meta" id="dur-label"></span>
    <span class="meta" id="size-label">{escaped_size}</span>
    <span class="sep"></span>
    <button id="btn-speed" title="Playback speed">1×</button>
    <button id="btn-loop" title="Toggle loop (L)">Loop</button>
    <button id="btn-mute" title="Toggle mute (M)">Mute</button>
  </div>

<script>
  const playerFrame = document.getElementById('player-frame');
  const video = document.getElementById('preview-video');
  const errCard = document.getElementById('error-card');
  const dimLabel = document.getElementById('dim-label');
  const durLabel = document.getElementById('dur-label');
  const sizeLabel = document.getElementById('size-label');
  const btnSpeed = document.getElementById('btn-speed');
  const btnLoop = document.getElementById('btn-loop');
  const btnMute = document.getElementById('btn-mute');

  if (!sizeLabel.textContent.trim()) {{
    sizeLabel.style.display = 'none';
  }}

  const SPEEDS = [0.5, 1.0, 1.5, 2.0];
  let speedIdx = 1;

  function formatDuration(secs) {{
    if (!Number.isFinite(secs) || secs < 0) return '';
    const total = Math.round(secs);
    const hrs = Math.floor(total / 3600);
    const mins = Math.floor((total % 3600) / 60);
    const rem = total % 60;
    const pad = (n) => String(n).padStart(2, '0');
    return hrs > 0 ? hrs + ':' + pad(mins) + ':' + pad(rem) : mins + ':' + pad(rem);
  }}

  function syncButtons() {{
    btnLoop.classList.toggle('active', video.loop);
    btnMute.classList.toggle('active', video.muted);
    btnMute.textContent = video.muted ? 'Muted' : 'Mute';
  }}

  video.addEventListener('loadedmetadata', () => {{
    if (video.videoWidth > 0 && video.videoHeight > 0) {{
      dimLabel.textContent = video.videoWidth + ' × ' + video.videoHeight;
    }}
    const d = formatDuration(video.duration);
    if (d) {{
      durLabel.textContent = d;
    }}
  }});

  video.addEventListener('error', () => {{
    playerFrame.style.display = 'none';
    errCard.classList.add('show');
  }});

  video.addEventListener('volumechange', syncButtons);

  btnSpeed.addEventListener('click', () => {{
    speedIdx = (speedIdx + 1) % SPEEDS.length;
    const rate = SPEEDS[speedIdx];
    video.playbackRate = rate;
    btnSpeed.textContent = rate + '×';
    btnSpeed.classList.toggle('active', rate !== 1.0);
  }});

  btnLoop.addEventListener('click', () => {{
    video.loop = !video.loop;
    syncButtons();
  }});

  btnMute.addEventListener('click', () => {{
    video.muted = !video.muted;
    syncButtons();
  }});

  window.addEventListener('keydown', (e) => {{
    if (e.code === 'Space') {{
      e.preventDefault();
      if (video.paused) video.play().catch(() => {{}});
      else video.pause();
    }} else if (e.key === 'ArrowLeft') {{
      e.preventDefault();
      video.currentTime = Math.max(0, video.currentTime - 5);
    }} else if (e.key === 'ArrowRight') {{
      e.preventDefault();
      video.currentTime = Math.min(video.duration || Infinity, video.currentTime + 5);
    }} else if (e.key === 'l' || e.key === 'L') {{
      e.preventDefault();
      video.loop = !video.loop;
      syncButtons();
    }} else if (e.key === 'm' || e.key === 'M') {{
      e.preventDefault();
      video.muted = !video.muted;
      syncButtons();
    }}
  }});
</script>
</body>
</html>"##,
        bg = theme.bg,
        surface = theme.surface,
        fg = theme.fg,
        muted = theme.muted,
        border = theme.border,
        accent = theme.accent,
    )
}

fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
#[path = "image_webview_tests.rs"]
mod tests;
