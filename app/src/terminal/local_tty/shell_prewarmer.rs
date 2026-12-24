//! Keeps a spare shell ready, so that a new session does not have to wait for startup files.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use settings::Setting as _;
use warp_core::SessionId;
use warp_terminal::focus_env::is_session_focus_env_var;
use warp_terminal::local_tty::prewarm::{
    AttachResult, PREWARMED_SHELL_ENV, PrewarmedShell, encode_attach_message,
};
use warpui::{AppContext, Entity, ModelContext, SingletonEntity};

use super::shell::ShellStarter;
use super::spawner::PtySpawner;
use super::terminal_manager::AttachedShell;
use super::{EventedPty as _, Pty, PtyOptions};
use crate::terminal::bootstrap::{init_shell_script_for_shell, script_for_shell};
use crate::terminal::general_settings::{GeneralSettings, GeneralSettingsChangedEvent};
use crate::terminal::shell::ShellType;

/// Startup files that keep failing without a session to answer them would otherwise run after
/// every new tab.
const MAX_CONSECUTIVE_FAILURES: usize = 3;

const SYSTEM_STARTUP_FILES: [&str; 4] =
    ["/etc/zshenv", "/etc/zprofile", "/etc/zshrc", "/etc/zlogin"];
const USER_STARTUP_FILES: [&str; 5] = [".zshenv", ".zprofile", ".zshrc", ".zlogin", ".profile"];

struct SpareShell {
    shell: PrewarmedShell,
    starter: ShellStarter,
    startup: StartupInputs,
}

/// Everything that shapes how a shell starts up, apart from the session it belongs to.
#[derive(Debug, PartialEq)]
struct StartupInputs {
    shell_path: PathBuf,
    enable_ssh_wrapper: bool,
    reuse_ssh_control_master: bool,
    shell_debug_mode: bool,
    honor_ps1: bool,
    node_version_chip_enabled: bool,
    startup_files_modified: Vec<Option<SystemTime>>,
}

impl StartupInputs {
    /// Returns `None` if the shell cannot be started ahead of time.
    fn new(options: &PtyOptions) -> Option<Self> {
        let ShellStarter::Direct(starter) = &options.shell_starter else {
            return None;
        };
        if starter.shell_type() != ShellType::Zsh {
            return None;
        }
        Some(Self {
            shell_path: starter.shell_path().to_owned(),
            enable_ssh_wrapper: options.enable_ssh_wrapper,
            reuse_ssh_control_master: options.reuse_ssh_control_master,
            shell_debug_mode: options.shell_debug_mode,
            honor_ps1: options.honor_ps1,
            node_version_chip_enabled: options.node_version_chip_enabled,
            startup_files_modified: startup_files_modified(),
        })
    }
}

fn startup_files_modified() -> Vec<Option<SystemTime>> {
    let user_directory = std::env::var_os("ZDOTDIR")
        .map(PathBuf::from)
        .or_else(dirs::home_dir)
        .unwrap_or_default();
    SYSTEM_STARTUP_FILES
        .iter()
        .map(PathBuf::from)
        .chain(
            USER_STARTUP_FILES
                .iter()
                .map(|name| user_directory.join(name)),
        )
        .map(|path| path.metadata().and_then(|file| file.modified()).ok())
        .collect()
}

pub struct ShellPrewarmer {
    spare: Option<SpareShell>,
    /// Options of the most recent session, which the next session is likely to share.
    latest_options: Option<PtyOptions>,
    consecutive_failures: usize,
}

impl ShellPrewarmer {
    pub fn new(ctx: &mut ModelContext<Self>) -> Self {
        ctx.subscribe_to_model(&GeneralSettings::handle(ctx), |me, _, event, ctx| {
            if matches!(event, GeneralSettingsChangedEvent::PrewarmShell { .. }) {
                me.consecutive_failures = 0;
                me.update_spare(ctx);
            }
        });
        Self {
            spare: None,
            latest_options: None,
            consecutive_failures: 0,
        }
    }

    /// Returns the ID that the next session will have if it attaches to the spare shell.
    #[cfg(feature = "integration_tests")]
    pub fn ready_session_id(&self) -> Option<SessionId> {
        self.spare
            .as_ref()
            .filter(|spare| spare.shell.is_ready())
            .map(|spare| spare.starter.session_id())
    }

    /// Ensures that a shell like the one of the given session is ready for the next session.
    pub(super) fn prepare_for_next_session(
        &mut self,
        options: PtyOptions,
        ctx: &mut ModelContext<Self>,
    ) {
        self.latest_options = Some(options);
        self.update_spare(ctx);
    }

    fn update_spare(&mut self, ctx: &mut ModelContext<Self>) {
        if !*GeneralSettings::as_ref(ctx).prewarm_shell.value() {
            self.spare = None;
            return;
        }
        let Some(options) = &self.latest_options else {
            return;
        };
        let Some(startup) = StartupInputs::new(options) else {
            return;
        };
        if let Some(spare) = self.spare.take() {
            if spare.shell.has_failed() {
                self.consecutive_failures += 1;
            } else if spare.startup == startup {
                self.spare = Some(spare);
                return;
            }
        }
        if self.consecutive_failures >= MAX_CONSECUTIVE_FAILURES {
            return;
        }
        self.spare = start_spare(options, startup, ctx);
    }

    /// Takes the spare shell if it is ready and started the same way as a shell with the given
    /// options would.
    pub(super) fn attach(
        &mut self,
        options: &PtyOptions,
        ctx: &mut ModelContext<Self>,
    ) -> Option<AttachedShell> {
        if !*GeneralSettings::as_ref(ctx).prewarm_shell.value() {
            return None;
        }
        let attach_message = attach_message(options.start_dir.as_deref(), &options.env_vars)?;
        let startup = StartupInputs::new(options)?;
        let spare = self.spare.take_if(|spare| spare.startup == startup)?;
        match spare.shell.try_attach() {
            AttachResult::Attached {
                mut pty,
                startup_output,
            } => {
                self.consecutive_failures = 0;
                pty.on_resize(&options.size);
                Some(AttachedShell {
                    starter: spare.starter,
                    pty,
                    startup_output,
                    attach_message,
                })
            }
            AttachResult::StillStarting => {
                self.spare = Some(spare);
                None
            }
            AttachResult::Unavailable => {
                self.consecutive_failures += 1;
                None
            }
        }
    }
}

/// Returns `None` if the startup files have to see the session's environment variables.
fn attach_message(
    working_directory: Option<&Path>,
    env_vars: &HashMap<OsString, OsString>,
) -> Option<Vec<u8>> {
    env_vars
        .keys()
        .all(|name| is_session_focus_env_var(name))
        .then(|| encode_attach_message(working_directory, env_vars))
        .flatten()
}

fn start_spare(
    options: &PtyOptions,
    startup: StartupInputs,
    ctx: &AppContext,
) -> Option<SpareShell> {
    // Spawning can take long, and only the terminal server can do it outside of the main thread.
    let client = PtySpawner::as_ref(ctx).terminal_server_client()?;
    let starter = options.shell_starter.replacement()?;
    let (init_script, bootstrap_script) = startup_scripts(starter.session_id());
    let options = PtyOptions {
        shell_starter: starter.clone(),
        start_dir: None,
        env_vars: HashMap::from([(PREWARMED_SHELL_ENV.into(), "1".into())]),
        ..options.clone()
    };
    let shell = PrewarmedShell::start(
        move || Pty::new_via_server(options, client),
        init_script,
        bootstrap_script,
    )
    .inspect_err(|error| log::warn!("Failed to start shell prewarmer: {error:#}"))
    .ok()?;
    Some(SpareShell {
        shell,
        starter,
        startup,
    })
}

fn startup_scripts(session_id: SessionId) -> (Vec<u8>, Cow<'static, [u8]>) {
    let mut init_script =
        init_shell_script_for_shell(ShellType::Zsh, &crate::ASSETS, session_id).into_bytes();
    init_script.extend_from_slice(ShellType::Zsh.execute_command_bytes());
    (
        init_script,
        script_for_shell(ShellType::Zsh, &crate::ASSETS),
    )
}

impl Entity for ShellPrewarmer {
    type Event = ();
}

impl SingletonEntity for ShellPrewarmer {}

#[cfg(test)]
#[path = "shell_prewarmer_tests.rs"]
mod tests;
