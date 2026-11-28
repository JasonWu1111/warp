use std::ops::Not;
use std::path::PathBuf;

use anyhow::anyhow;
use grep::printer::JSONBuilder;
use grep::regex::RegexMatcherBuilder;
use grep::searcher::{BinaryDetection, SearcherBuilder};
use ignore::{WalkBuilder, WalkState};
use string_offset::ByteOffset;

/// Maximum line length (in bytes) the ripgrep searcher will tolerate.
/// Files containing lines longer than this are skipped, preventing
/// unbounded memory growth from minified or generated files.
/// Only applied in single-line mode; multiline search needs the full file
/// in memory so the limit would be per-file rather than per-line.
const SEARCHER_LINE_HEAP_LIMIT: usize = 64 * 1024;

/// A single submatch span within a matched line.
#[derive(Clone, Debug)]
pub struct Submatch {
    /// Byte offset into `line_text` where this submatch starts.
    pub byte_start: ByteOffset,
    /// Byte offset into `line_text` where this submatch ends (exclusive).
    pub byte_end: ByteOffset,
}

/// A single search match: one line in one file, with submatch highlights.
#[derive(Clone, Debug)]
pub struct Match {
    pub file_path: PathBuf,
    pub line_number: u32,
    pub line_text: String,
    pub submatches: Vec<Submatch>,
}

/// Entry point for the ripgrep subprocess.
///
/// Runs a ripgrep search in-process and writes JSON results to stdout.
/// The main Warp process spawns this via the `ripgrep-search` CLI
/// subcommand and reads the JSON output.
pub fn run_search_subprocess(
    patterns: &[String],
    paths: Vec<PathBuf>,
    ignore_case: bool,
    multiline: bool,
    #[cfg_attr(not(unix), allow(unused_variables))] parent_pid: Option<u32>,
) -> anyhow::Result<()> {
    #[cfg(unix)]
    crate::monitor_parent_and_exit_on_change(parent_pid);

    if patterns.is_empty() {
        return Err(anyhow!("No patterns specified"));
    }
    if paths.is_empty() {
        return Err(anyhow!("No paths specified"));
    }

    let mut matcher_builder = RegexMatcherBuilder::new();
    matcher_builder.case_insensitive(ignore_case);
    if multiline {
        matcher_builder.line_terminator(None);
    }
    let matcher = matcher_builder.build_many(patterns)?;

    let stdout = std::sync::Mutex::new(std::io::stdout());

    let mut walker_builder = WalkBuilder::new(&paths[0]);
    for path in paths.iter().skip(1) {
        walker_builder.add(path);
    }
    let walker = walker_builder.build_parallel();

    walker.run(|| {
        let matcher = matcher.clone();
        let stdout = &stdout;

        // Allocate once per thread and reuse across entries.
        let mut buf = Vec::new();
        let mut searcher = SearcherBuilder::new()
            .binary_detection(BinaryDetection::quit(b'\x00'))
            .line_number(true)
            .multi_line(multiline)
            .heap_limit(multiline.not().then_some(SEARCHER_LINE_HEAP_LIMIT))
            .build();

        Box::new(move |entry| {
            let entry = match entry {
                Ok(entry) => entry,
                Err(err) => {
                    log::warn!("ripgrep walk error: {err}");
                    return WalkState::Continue;
                }
            };

            if !entry.file_type().is_some_and(|ft| ft.is_file()) {
                return WalkState::Continue;
            }

            // Search into the thread-local buffer, then flush the
            // complete JSON lines to stdout under a lock so that
            // output from parallel threads never interleaves.
            buf.clear();
            let mut printer = JSONBuilder::new().build(std::io::Cursor::new(&mut buf));

            if let Err(err) = searcher.search_path(
                &matcher,
                entry.path(),
                printer.sink_with_path(&matcher, entry.path()),
            ) {
                log::warn!(
                    "ripgrep search error for {}: {}",
                    entry.path().display(),
                    err
                );
            }

            if !buf.is_empty() {
                let Ok(mut out) = stdout.lock() else {
                    // Mutex poisoned — another search thread panicked.
                    return WalkState::Quit;
                };
                use std::io::Write;
                if out.write_all(&buf).is_err() {
                    // Stdout pipe is broken (parent likely cancelled the
                    // search), so stop walking.
                    return WalkState::Quit;
                }
            }

            WalkState::Continue
        })
    });

    Ok(())
}

#[cfg(not(target_family = "wasm"))]
mod process_impl {
    use std::path::PathBuf;
    use std::process::Stdio;

    use futures::StreamExt as _;
    use futures::io::{AsyncBufReadExt as _, BufReader};
    use futures::stream::Stream;

    use super::{Match, Submatch};
    use crate::types::RipgrepMessage;

    /// Searches `paths` for lines matching `patterns` and returns all results.
    ///
    /// Spawns a child process that runs the ripgrep search, collects every
    /// match, and returns them once the search is complete.
    ///
    /// For incremental results, use [`search_streaming`] instead.
    pub async fn search(
        patterns: &[String],
        paths: &[PathBuf],
        ignore_case: bool,
        multiline: bool,
    ) -> anyhow::Result<Vec<Match>> {
        let stream = search_streaming(patterns, paths, ignore_case, multiline)?;
        Ok(stream.collect().await)
    }

    /// Searches `paths` for lines matching `patterns`, returning a stream
    /// of matches as they are found.
    ///
    /// This is the preferred entry point when responsiveness matters (e.g.
    /// the global search UI). The caller controls batching and throttling.
    pub fn search_streaming(
        patterns: &[String],
        paths: &[PathBuf],
        ignore_case: bool,
        multiline: bool,
    ) -> anyhow::Result<impl Stream<Item = Match>> {
        let child = spawn_search_process(patterns, paths, ignore_case, multiline)?;
        Ok(match_stream_from_child(child))
    }

    /// Spawns the warp CLI with the `ripgrep-search` subcommand.
    fn spawn_search_process(
        patterns: &[String],
        paths: &[PathBuf],
        ignore_case: bool,
        multiline: bool,
    ) -> Result<async_process::Child, std::io::Error> {
        let current_exe = std::env::current_exe()?;
        let mut cmd = command::r#async::Command::new(current_exe);

        cmd.arg(warp_cli::ripgrep_search_subcommand())
            .arg(warp_cli::parent_flag());

        if ignore_case {
            cmd.arg("--ignore-case");
        }

        if multiline {
            cmd.arg("--multiline");
        }

        for pattern in patterns {
            cmd.arg(pattern);
        }

        for path in paths {
            cmd.arg(path);
        }

        cmd.kill_on_drop(true)
            .stdin(Stdio::null())
            .stdout(Stdio::piped());

        cmd.spawn()
    }

    /// Turns a child process (with piped stdout) into a stream of parsed matches.
    fn match_stream_from_child(mut child: async_process::Child) -> impl Stream<Item = Match> {
        let stdout = child
            .stdout
            .take()
            .expect("spawn_search_process must pipe stdout");
        let reader = BufReader::new(stdout);

        futures::stream::unfold((reader, child), |(mut reader, child)| async move {
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line).await {
                    Ok(0) | Err(_) => return None,
                    Ok(_) => {}
                }
                if line.trim().is_empty() {
                    continue;
                }
                match serde_json::from_str::<RipgrepMessage>(&line) {
                    Ok(RipgrepMessage::Match { data }) => {
                        let submatches = data
                            .submatches
                            .into_iter()
                            .map(|s| Submatch {
                                byte_start: s.start,
                                byte_end: s.end,
                            })
                            .collect();
                        let m = Match {
                            file_path: PathBuf::from(data.path.text),
                            line_number: data.line_number,
                            line_text: data.lines.text,
                            submatches,
                        };
                        return Some((m, (reader, child)));
                    }
                    Ok(RipgrepMessage::Begin | RipgrepMessage::End) => continue,
                    Err(err) => {
                        log::warn!("ripgrep: failed to parse JSON line: {err}");
                        continue;
                    }
                }
            }
        })
    }
}

#[cfg(not(target_family = "wasm"))]
pub use process_impl::{search, search_streaming};

/// A local file discovered under one of the searched root directories.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollectedFile {
    pub root: PathBuf,
    pub relative_path: String,
}

/// Walks `roots` respecting `.gitignore` and standard ignore rules (including
/// dotfiles other than `.git`), returning up to `max_files` regular files paired
/// with their owning root directory plus whether the cap was reached.
pub fn collect_local_files(roots: &[PathBuf], max_files: usize) -> (Vec<CollectedFile>, bool) {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    if roots.is_empty() || max_files == 0 {
        return (Vec::new(), false);
    }

    let results = Mutex::new(Vec::new());
    let count = AtomicUsize::new(0);
    let truncated = AtomicBool::new(false);

    for root in roots {
        if truncated.load(Ordering::Relaxed) {
            break;
        }
        if !root.is_dir() {
            continue;
        }

        let mut builder = WalkBuilder::new(root);
        builder
            .hidden(false)
            .filter_entry(|entry| !(entry.depth() > 0 && entry.file_name() == ".git"));

        struct BatchFlusher<'a> {
            results: &'a Mutex<Vec<CollectedFile>>,
            batch: Vec<CollectedFile>,
        }

        impl Drop for BatchFlusher<'_> {
            fn drop(&mut self) {
                if !self.batch.is_empty()
                    && let Ok(mut guard) = self.results.lock()
                {
                    guard.append(&mut self.batch);
                }
            }
        }

        let root_ref = root.as_path();
        builder.build_parallel().run(|| {
            let count = &count;
            let truncated = &truncated;
            let mut flusher = BatchFlusher {
                results: &results,
                batch: Vec::new(),
            };

            Box::new(move |entry| {
                if count.load(Ordering::Relaxed) >= max_files {
                    truncated.store(true, Ordering::Relaxed);
                    return WalkState::Quit;
                }

                let Ok(entry) = entry else {
                    return WalkState::Continue;
                };

                if !entry.file_type().is_some_and(|ft| ft.is_file()) {
                    return WalkState::Continue;
                }

                let Ok(rel) = entry.path().strip_prefix(root_ref) else {
                    return WalkState::Continue;
                };
                let relative_path = rel.to_string_lossy().replace('\\', "/");
                if relative_path.is_empty() {
                    return WalkState::Continue;
                }

                let prev = count.fetch_add(1, Ordering::Relaxed);
                if prev >= max_files {
                    truncated.store(true, Ordering::Relaxed);
                    return WalkState::Quit;
                }

                flusher.batch.push(CollectedFile {
                    root: root_ref.to_path_buf(),
                    relative_path,
                });

                if flusher.batch.len() >= 256
                    && let Ok(mut guard) = flusher.results.lock()
                {
                    guard.append(&mut flusher.batch);
                }

                WalkState::Continue
            })
        });
    }

    let mut collected = results.into_inner().unwrap_or_default();
    collected.truncate(max_files);
    (collected, truncated.load(Ordering::Relaxed))
}

#[cfg(test)]
#[path = "search_tests.rs"]
mod tests;
