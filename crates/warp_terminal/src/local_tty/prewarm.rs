//! Runs a shell's startup files ahead of time, so that a new session can attach to a shell that is
//! already initialized.
//!
//! `warp_wait_for_session` in `zsh_body.sh` is the shell's side of this protocol. Changing the
//! environment variable, the ready marker, or the attach message requires updating both.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::RawFd;
use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use anyhow::{Result, bail, ensure};
use instant::Instant;
use memchr::memmem;
use parking_lot::Mutex;

use super::{EventedPty, EventedReadWrite, Pty};

/// Tells the bootstrap script to wait for a session once the shell has finished starting up.
pub const PREWARMED_SHELL_ENV: &str = "WARP_PREWARMED_SHELL";

/// Emitted by the bootstrap script when the shell starts waiting for a session.
const READY_MARKER: &[u8] = b"\x1b]9281;prewarmed\x07";

/// Delimiters of a shell hook. The first hook signals that the shell reads the bootstrap script
/// from the PTY next.
const HOOK_START: &[u8] = b"\x1bP$d";
const HOOK_END: &[u8] = b"\x1b\\";

/// Startup files that prompt for input never finish on their own.
const STARTUP_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_STARTUP_OUTPUT: usize = 1024 * 1024;
const POLL_INTERVAL: Duration = Duration::from_millis(100);

/// The terminal line discipline drops input past 1024 bytes in a single line on macOS.
const MAX_ATTACH_LINE: usize = 1000;

/// A shell that starts up in the background and then waits for a session.
///
/// Dropping it terminates the shell, unless a session has attached.
pub struct PrewarmedShell {
    state: Arc<Mutex<State>>,
}

enum State {
    Starting,
    Ready { pty: Pty, startup_output: Vec<u8> },
    Finished,
}

pub enum AttachResult {
    Attached {
        pty: Pty,
        /// Everything the shell printed during startup, for the session's terminal to replay.
        startup_output: Vec<u8>,
    },
    StillStarting,
    Unavailable,
}

impl PrewarmedShell {
    /// Starts a shell on a background thread. `spawn` must set [`PREWARMED_SHELL_ENV`] in the
    /// shell's environment.
    pub fn start(
        spawn: impl FnOnce() -> Result<Pty> + Send + 'static,
        init_script: Vec<u8>,
        bootstrap_script: Cow<'static, [u8]>,
    ) -> io::Result<Self> {
        let state = Arc::new(Mutex::new(State::Starting));
        let thread_state = state.clone();
        thread::Builder::new()
            .name("Shell prewarmer".into())
            .spawn(move || {
                let mut pty = match spawn() {
                    Ok(pty) => pty,
                    Err(error) => {
                        log::warn!("Failed to spawn prewarmed shell: {error:#}");
                        *thread_state.lock() = State::Finished;
                        return;
                    }
                };
                let is_cancelled = || matches!(*thread_state.lock(), State::Finished);
                let result = run_startup(&mut pty, init_script, bootstrap_script, is_cancelled);

                let mut state = thread_state.lock();
                match (&*state, result) {
                    (State::Starting, Ok(startup_output)) => {
                        *state = State::Ready {
                            pty,
                            startup_output,
                        };
                        return;
                    }
                    (State::Starting, Err(error)) => {
                        log::warn!("Prewarmed shell did not start: {error:#}");
                    }
                    (State::Ready { .. } | State::Finished, _) => {}
                }
                *state = State::Finished;
                drop(state);
                terminate(pty);
            })?;
        Ok(Self { state })
    }

    /// Returns whether a session can attach to the shell.
    pub fn is_ready(&self) -> bool {
        matches!(*self.state.lock(), State::Ready { .. })
    }

    /// Returns whether the shell failed to start.
    pub fn has_failed(&self) -> bool {
        matches!(*self.state.lock(), State::Finished)
    }

    /// Hands the shell over if it has finished starting up. The caller must write the message
    /// from [`encode_attach_message`] to the PTY for the shell to continue.
    pub fn try_attach(&self) -> AttachResult {
        let mut state = self.state.lock();
        match std::mem::replace(&mut *state, State::Finished) {
            State::Starting => {
                *state = State::Starting;
                AttachResult::StillStarting
            }
            State::Ready {
                mut pty,
                startup_output,
            } => {
                if pty.next_child_event().is_some() || is_hung_up(pty.get_fd()) {
                    terminate_in_background(pty);
                    return AttachResult::Unavailable;
                }
                AttachResult::Attached {
                    pty,
                    startup_output,
                }
            }
            State::Finished => AttachResult::Unavailable,
        }
    }
}

impl Drop for PrewarmedShell {
    fn drop(&mut self) {
        let state = std::mem::replace(&mut *self.state.lock(), State::Finished);
        if let State::Ready { pty, .. } = state {
            terminate_in_background(pty);
        }
    }
}

/// Terminating waits for the shell to exit, which must not block the caller.
fn terminate_in_background(pty: Pty) {
    if let Err(error) = thread::Builder::new()
        .name("Shell prewarmer cleanup".into())
        .spawn(move || terminate(pty))
    {
        log::warn!("Failed to terminate prewarmed shell: {error:#}");
    }
}

fn terminate(pty: Pty) {
    if let Err(error) = pty.kill() {
        log::warn!("Failed to terminate prewarmed shell: {error:#}");
    }
}

/// Encodes the working directory and environment variables of the session that attaches to a
/// prewarmed shell. Returns `None` if a value cannot be typed into a terminal unchanged.
pub fn encode_attach_message(
    working_directory: Option<&Path>,
    env_vars: &HashMap<OsString, OsString>,
) -> Option<Vec<u8>> {
    let working_directory = match working_directory {
        Some(path) => path.to_str()?,
        None => "",
    };
    let mut message = Vec::new();
    push_line(&mut message, working_directory)?;
    for (name, value) in env_vars {
        let name = name.to_str().filter(|name| is_identifier(name))?;
        push_line(&mut message, &format!("{name}={}", value.to_str()?))?;
    }
    message.push(b'\n');
    Some(message)
}

fn push_line(message: &mut Vec<u8>, line: &str) -> Option<()> {
    if line.len() > MAX_ATTACH_LINE || line.contains(char::is_control) {
        return None;
    }
    message.extend_from_slice(line.as_bytes());
    message.push(b'\n');
    Some(())
}

fn is_identifier(name: &str) -> bool {
    !name.starts_with(|c: char| c.is_ascii_digit())
        && !name.is_empty()
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Drives the shell through its bootstrap and returns its output once it waits for a session.
fn run_startup(
    pty: &mut Pty,
    init_script: Vec<u8>,
    bootstrap_script: Cow<'static, [u8]>,
    is_cancelled: impl Fn() -> bool,
) -> Result<Vec<u8>> {
    let deadline = Instant::now() + STARTUP_TIMEOUT;
    let mut input: Cow<'static, [u8]> = init_script.into();
    let mut written = 0;
    let mut bootstrap_script = Some(bootstrap_script);
    let mut output = Vec::new();
    let mut buffer = [0; 16 * 1024];

    loop {
        ensure!(!is_cancelled(), "cancelled");
        ensure!(Instant::now() < deadline, "startup files did not finish");
        ensure!(
            output.len() <= MAX_STARTUP_OUTPUT,
            "startup files printed too much output"
        );
        wait_for_io(pty.get_fd(), written < input.len())?;

        if written < input.len()
            && let Some(count) = unless_blocked(pty.writer().write(&input[written..]))?
        {
            written += count;
        }

        let Some(count) = unless_blocked(pty.reader().read(&mut buffer))? else {
            continue;
        };
        if count == 0 {
            bail!("shell exited");
        }
        let search_start = output.len().saturating_sub(READY_MARKER.len());
        output.extend_from_slice(&buffer[..count]);

        if bootstrap_script.is_some() {
            if contains_hook(&output) {
                input = bootstrap_script.take().unwrap_or_default();
                written = 0;
            }
        } else if let Some(offset) = memmem::find(&output[search_start..], READY_MARKER) {
            let start = search_start + offset;
            output.drain(start..start + READY_MARKER.len());
            return Ok(output);
        }
    }
}

fn contains_hook(output: &[u8]) -> bool {
    memmem::find(output, HOOK_START)
        .is_some_and(|start| memmem::find(&output[start..], HOOK_END).is_some())
}

fn wait_for_io(fd: RawFd, wants_write: bool) -> io::Result<()> {
    let mut events = libc::POLLIN;
    if wants_write {
        events |= libc::POLLOUT;
    }
    poll_fd(fd, events, POLL_INTERVAL).map(drop)
}

/// Returns whether the shell's side of the PTY is closed.
fn is_hung_up(fd: RawFd) -> bool {
    poll_fd(fd, libc::POLLIN, Duration::ZERO)
        .map_or(true, |events| events & (libc::POLLHUP | libc::POLLERR) != 0)
}

fn poll_fd(fd: RawFd, events: libc::c_short, timeout: Duration) -> io::Result<libc::c_short> {
    let mut poll_fd = libc::pollfd {
        fd,
        events,
        revents: 0,
    };
    let result = unsafe { libc::poll(&mut poll_fd, 1, timeout.as_millis() as libc::c_int) };
    if result < 0 {
        let error = io::Error::last_os_error();
        if error.kind() != ErrorKind::Interrupted {
            return Err(error);
        }
    }
    Ok(poll_fd.revents)
}

fn unless_blocked(result: io::Result<usize>) -> io::Result<Option<usize>> {
    match result {
        Ok(count) => Ok(Some(count)),
        Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

#[cfg(test)]
#[path = "prewarm_tests.rs"]
mod tests;
