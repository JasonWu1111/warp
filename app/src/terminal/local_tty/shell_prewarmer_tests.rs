use std::io::{ErrorKind, Read as _, Write as _};
use std::time::Duration;

use instant::Instant;
use nix::errno::Errno;
use nix::sys::signal::kill;
use nix::unistd::Pid;
use tempfile::TempDir;
use warpui::{App, SingletonEntity as _};

use super::super::EventedReadWrite as _;
use super::super::shell::DirectShellStarter;
use super::super::spawner::{PtySpawnHooks, PtySpawnMode};
use super::*;
use crate::terminal::SizeInfo;
use crate::test_util::settings::initialize_settings_for_tests;

const ZSH: &str = "/bin/zsh";
const TIMEOUT: Duration = Duration::from_secs(30);

struct NoHooks;

impl PtySpawnHooks for NoHooks {
    fn before_spawn(&self) {}
    fn after_spawn(&self) {}
    fn spawned(&self, _: PtySpawnMode, _: &mut AppContext) {}
}

fn options(shell_type: ShellType, shell_path: &str) -> PtyOptions {
    let starter = DirectShellStarter::new_for_test(shell_type, shell_path.into(), Vec::new());
    PtyOptions {
        size: SizeInfo::new_without_font_metrics(24, 80),
        window_id: None,
        shell_starter: ShellStarter::Direct(starter).replacement().unwrap(),
        start_dir: None,
        env_vars: HashMap::new(),
        enable_ssh_wrapper: false,
        reuse_ssh_control_master: false,
        shell_debug_mode: false,
        honor_ps1: false,
        node_version_chip_enabled: false,
        close_fds: true,
    }
}

fn wait_until(description: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + TIMEOUT;
    while !condition() {
        assert!(Instant::now() < deadline, "timed out: {description}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Starts a spare zsh that reads its startup files from `home`, and returns it with its pid.
fn start_real_spare(home: &TempDir, app: &mut App) -> (SpareShell, u32) {
    app.add_singleton_model(|_| PtySpawner::new_for_test());
    let mut options = options(ShellType::Zsh, ZSH);
    let startup = StartupInputs::new(&options).unwrap();
    let starter = options.shell_starter.clone();
    options.env_vars = HashMap::from([
        ("HOME".into(), home.path().into()),
        ("ZDOTDIR".into(), home.path().into()),
        (PREWARMED_SHELL_ENV.into(), "1".into()),
    ]);
    let pty = app
        .update(|ctx| Pty::new(options, &NoHooks, ctx))
        .expect("zsh should spawn");
    let pid = pty.get_pid();
    let (init_script, bootstrap_script) = startup_scripts(starter.session_id());
    let shell = PrewarmedShell::start(move || Ok(pty), init_script, bootstrap_script).unwrap();
    let spare = SpareShell {
        shell,
        starter,
        startup,
    };
    (spare, pid)
}

fn read_until(pty: &mut Pty, output: &mut String, expected: &str) {
    let mut buffer = [0; 4096];
    wait_until(expected, || {
        match pty.reader().read(&mut buffer) {
            Ok(count) => output.push_str(&String::from_utf8_lossy(&buffer[..count])),
            Err(error) => assert_eq!(error.kind(), ErrorKind::WouldBlock),
        }
        output.contains(expected)
    });
}

fn is_running(pid: u32) -> bool {
    kill(Pid::from_raw(pid as i32), None) != Err(Errno::ESRCH)
}

#[test]
fn session_continues_with_a_spare_shell_in_its_own_directory_and_environment() {
    if !Path::new(ZSH).exists() {
        return;
    }
    App::test((), |mut app| async move {
        initialize_settings_for_tests(&mut app);
        let home = TempDir::new().unwrap();
        std::fs::write(home.path().join(".zshrc"), "FROM_STARTUP_FILE=loaded\n").unwrap();
        let project = home.path().join("my project");
        std::fs::create_dir(&project).unwrap();
        let (spare, _) = start_real_spare(&home, &mut app);
        let spare_session_id = spare.starter.session_id();
        let prewarmer = app.add_singleton_model(ShellPrewarmer::new);
        prewarmer.update(&mut app, |prewarmer, _| prewarmer.spare = Some(spare));

        let session_options = PtyOptions {
            size: SizeInfo::new_without_font_metrics(40, 123),
            start_dir: Some(project.clone()),
            env_vars: HashMap::from([("WARP_FOCUS_URL".into(), "warp://session/1".into())]),
            ..options(ShellType::Zsh, ZSH)
        };
        let mut attached = None;
        wait_until("spare shell is ready", || {
            attached = prewarmer.update(&mut app, |prewarmer, ctx| {
                prewarmer.attach(&session_options, ctx)
            });
            attached.is_some()
        });
        let mut attached = attached.unwrap();
        assert_eq!(attached.starter.session_id(), spare_session_id);
        assert!(prewarmer.read(&app, |prewarmer, _| prewarmer.spare.is_none()));

        let startup_output = String::from_utf8_lossy(&attached.startup_output).into_owned();
        assert!(startup_output.contains(&hex::encode(r#""hook": "Bootstrapped""#)));

        let pty = &mut attached.pty;
        pty.writer().write_all(&attached.attach_message).unwrap();
        let mut output = String::new();
        let working_directory = format!(r#""pwd": "{}""#, project.display());
        read_until(pty, &mut output, &hex::encode(working_directory));
        for input in [project.to_str().unwrap(), "WARP_FOCUS_URL="] {
            assert!(!output.contains(input), "echoed input: {output:?}");
        }

        pty.writer()
            .write_all(b"print -r -- \"<$FROM_STARTUP_FILE|$WARP_FOCUS_URL|$COLUMNS>\"\n")
            .unwrap();
        read_until(pty, &mut output, "<loaded|warp://session/1|123>");
        attached.pty.kill().unwrap();
    });
}

#[test]
fn turning_the_setting_off_terminates_the_spare_shell() {
    if !Path::new(ZSH).exists() {
        return;
    }
    App::test((), |mut app| async move {
        initialize_settings_for_tests(&mut app);
        let home = TempDir::new().unwrap();
        let (spare, pid) = start_real_spare(&home, &mut app);
        let prewarmer = app.add_singleton_model(ShellPrewarmer::new);
        prewarmer.update(&mut app, |prewarmer, _| prewarmer.spare = Some(spare));
        assert!(is_running(pid));

        GeneralSettings::handle(&app).update(&mut app, |settings, ctx| {
            settings.prewarm_shell.set_value(false, ctx).unwrap();
        });

        assert!(prewarmer.read(&app, |prewarmer, _| prewarmer.spare.is_none()));
        wait_until("spare shell exits", || !is_running(pid));
        let attached = prewarmer.update(&mut app, |prewarmer, ctx| {
            prewarmer.attach(&options(ShellType::Zsh, ZSH), ctx)
        });
        assert!(attached.is_none());
    });
}

#[test]
fn only_zsh_is_started_ahead_of_time() {
    assert!(StartupInputs::new(&options(ShellType::Zsh, ZSH)).is_some());
    assert!(StartupInputs::new(&options(ShellType::Bash, "/bin/bash")).is_none());
}

#[test]
fn startup_inputs_ignore_the_session_but_not_the_settings() {
    let base = options(ShellType::Zsh, ZSH);
    let other_session = PtyOptions {
        size: SizeInfo::new_without_font_metrics(50, 200),
        start_dir: Some("/tmp".into()),
        ..options(ShellType::Zsh, ZSH)
    };
    assert_eq!(
        StartupInputs::new(&base),
        StartupInputs::new(&other_session)
    );

    let other_settings = PtyOptions {
        honor_ps1: true,
        ..base.clone()
    };
    assert_ne!(
        StartupInputs::new(&base),
        StartupInputs::new(&other_settings)
    );
}

#[test]
fn sessions_with_custom_environment_variables_start_their_own_shell() {
    let focus_url = ("WARP_FOCUS_URL".into(), "warp://session/1".into());
    let custom = ("CUSTOM_SETUP_VALUE".into(), "1".into());
    assert!(attach_message(None, &HashMap::from([focus_url.clone()])).is_some());
    assert!(attach_message(None, &HashMap::from([focus_url, custom])).is_none());
}
