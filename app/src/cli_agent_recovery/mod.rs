pub mod resolver;
pub mod store;
pub mod types;

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::time::Duration;

use chrono::Utc;
use instant::Instant;
use warpui::r#async::{SpawnedFutureHandle, Timer};
use warpui::{
    Entity, EntityId, ModelContext, ModelHandle, SingletonEntity, ViewHandle, WeakModelHandle,
    WeakViewHandle,
};

use self::resolver::{ResolveSessionRequest, is_process_alive, resolve_session_id};
#[cfg(not(test))]
use self::store::{load_interrupted_sessions, store_file_path};
use self::store::{remove_consumed_session, sync_process_sessions};
use self::types::{
    InterruptedAgentSession, RecoverableAgent, build_recovery_serialized_block, encode_pane_uuid,
    is_plausible_session_id,
};
use crate::session_management::CommandContext;
use crate::terminal::TerminalManager;
use crate::terminal::cli_agent_sessions::{CLIAgentSessionsModel, CLIAgentSessionsModelEvent};
use crate::terminal::view::TerminalView;

const DELAYED_RESOLVE_WAIT: Duration = Duration::from_millis(2_500);
const TERMINATION_RESOLVE_BUDGET: Duration = Duration::from_millis(150);

struct RegisteredPane {
    pane_uuid_hex: String,
    terminal_manager: WeakModelHandle<Box<dyn TerminalManager>>,
    terminal_view: WeakViewHandle<TerminalView>,
}

#[derive(Debug, Clone)]
struct LiveAgentRecord {
    pane_uuid_hex: String,
    agent: RecoverableAgent,
    session_id: Option<String>,
    cwd: Option<String>,
    summary: Option<String>,
    started_at_secs: i64,
    updated_at_secs: i64,
}

impl LiveAgentRecord {
    fn to_interrupted_session(&self, owner_warp_pid: u32) -> InterruptedAgentSession {
        InterruptedAgentSession {
            pane_uuid_hex: self.pane_uuid_hex.clone(),
            owner_warp_pid,
            agent: self.agent,
            session_id: self.session_id.clone(),
            resume_command: self.agent.resume_command(self.session_id.as_deref()),
            cwd: self.cwd.clone(),
            summary: self.summary.clone(),
            started_at_secs: self.started_at_secs,
            updated_at_secs: self.updated_at_secs,
        }
    }
}

type PersistFingerprint = Vec<(String, RecoverableAgent, Option<String>, Option<String>)>;

struct PendingResolve {
    generation: u64,
    _task: SpawnedFutureHandle,
}

/// Tracks running CLI agent sessions per terminal pane so that when WarpX restarts after an
/// upgrade or crash, restored tabs surface a resumable block and pre-filled resume command.
pub struct CLIAgentRecoveryModel {
    store_path: Option<PathBuf>,
    current_pid: u32,
    terminating: bool,
    pane_registry: HashMap<EntityId, RegisteredPane>,
    live_sessions: HashMap<EntityId, LiveAgentRecord>,
    pending_recovery: BTreeMap<String, InterruptedAgentSession>,
    consumed_pane_uuids: Vec<String>,
    pending_resolves: HashMap<EntityId, PendingResolve>,
    next_resolve_generation: u64,
    last_persisted_fingerprint: Option<PersistFingerprint>,
}

impl Entity for CLIAgentRecoveryModel {
    type Event = ();
}

impl SingletonEntity for CLIAgentRecoveryModel {}

impl CLIAgentRecoveryModel {
    pub fn new(ctx: &mut ModelContext<Self>) -> Self {
        let current_pid = std::process::id();

        if ctx.has_singleton_model::<CLIAgentSessionsModel>() {
            let cli_agent_sessions = CLIAgentSessionsModel::handle(ctx);
            ctx.subscribe_to_model(&cli_agent_sessions, |model, _, event, ctx| {
                model.on_cli_agent_event(event, ctx);
            });
        }

        #[cfg(not(test))]
        let (store_path, pending_recovery) = {
            let path = store_file_path();
            let pending = path
                .as_deref()
                .map(|p| load_interrupted_sessions(p, current_pid, is_process_alive))
                .unwrap_or_default();
            (path, pending)
        };

        #[cfg(test)]
        let (store_path, pending_recovery) = (None, BTreeMap::new());

        Self {
            store_path,
            current_pid,
            terminating: false,
            pane_registry: HashMap::new(),
            live_sessions: HashMap::new(),
            pending_recovery,
            consumed_pane_uuids: Vec::new(),
            pending_resolves: HashMap::new(),
            next_resolve_generation: 0,
            last_persisted_fingerprint: None,
        }
    }

    /// Associates a newly created terminal pane with its persistent pane UUID and handles so CLI
    /// agent lifecycle events in that pane can be tracked.
    pub fn register_pane(
        &mut self,
        terminal_view_id: EntityId,
        pane_uuid: &[u8],
        terminal_manager: &ModelHandle<Box<dyn TerminalManager>>,
        terminal_view: &ViewHandle<TerminalView>,
    ) {
        self.pane_registry.insert(
            terminal_view_id,
            RegisteredPane {
                pane_uuid_hex: encode_pane_uuid(pane_uuid),
                terminal_manager: terminal_manager.downgrade(),
                terminal_view: terminal_view.downgrade(),
            },
        );
    }

    /// Removes a permanently closed pane from tracking and updates the recovery store unless the
    /// whole application is currently terminating.
    pub fn unregister_pane(&mut self, terminal_view_id: EntityId) {
        self.pane_registry.remove(&terminal_view_id);
        self.pending_resolves.remove(&terminal_view_id);
        if !self.terminating && self.live_sessions.remove(&terminal_view_id).is_some() {
            self.persist_async();
        }
    }

    /// Claims and removes any interrupted CLI agent session previously recorded for `pane_uuid`.
    pub fn take_interrupted_session(
        &mut self,
        pane_uuid: &[u8],
    ) -> Option<InterruptedAgentSession> {
        let pane_uuid_hex = encode_pane_uuid(pane_uuid);
        let session = self.pending_recovery.remove(&pane_uuid_hex)?;
        self.consumed_pane_uuids.push(pane_uuid_hex.clone());
        if let Some(path) = self.store_path.clone() {
            let _ = std::thread::Builder::new()
                .name("warpx-agent-recovery-consume".into())
                .spawn(move || {
                    let _ = remove_consumed_session(&path, &pane_uuid_hex);
                });
        }
        Some(session)
    }

    pub fn on_cli_agent_event(
        &mut self,
        event: &CLIAgentSessionsModelEvent,
        ctx: &mut ModelContext<Self>,
    ) {
        if self.terminating {
            return;
        }

        match event {
            CLIAgentSessionsModelEvent::Started {
                terminal_view_id,
                agent,
            }
            | CLIAgentSessionsModelEvent::StatusChanged {
                terminal_view_id,
                agent,
                ..
            }
            | CLIAgentSessionsModelEvent::SessionUpdated {
                terminal_view_id,
                agent,
            } => {
                let Some(recoverable) = RecoverableAgent::from_cli_agent(*agent) else {
                    return;
                };
                self.upsert_live_session(*terminal_view_id, recoverable, ctx);
            }
            CLIAgentSessionsModelEvent::Ended {
                terminal_view_id, ..
            } => {
                self.pending_resolves.remove(terminal_view_id);
                if self.live_sessions.remove(terminal_view_id).is_some() {
                    self.persist_async();
                }
            }
            CLIAgentSessionsModelEvent::InputSessionChanged { .. }
            | CLIAgentSessionsModelEvent::BrowserToolUsed { .. } => {}
        }
    }

    /// Freezes recovery state during app shutdown, performs a bounded final pass to resolve any
    /// still-missing session IDs while PTY children are alive, and flushes the store synchronously.
    pub fn prepare_for_termination(&mut self, ctx: &mut ModelContext<Self>) {
        self.terminating = true;
        self.pending_resolves.clear();

        if self.live_sessions.is_empty()
            && self.consumed_pane_uuids.is_empty()
            && self
                .last_persisted_fingerprint
                .as_ref()
                .is_none_or(Vec::is_empty)
        {
            return;
        }

        let started = Instant::now();
        let unresolved_ids: Vec<EntityId> = self
            .live_sessions
            .iter()
            .filter(|(_, record)| record.session_id.is_none())
            .map(|(&id, _)| id)
            .collect();

        for terminal_view_id in unresolved_ids {
            if started.elapsed() >= TERMINATION_RESOLVE_BUDGET {
                break;
            }
            let Some(req) = self.build_resolve_request(terminal_view_id, ctx) else {
                continue;
            };
            if let Some(resolved_id) = resolve_session_id(&req)
                && let Some(record) = self.live_sessions.get_mut(&terminal_view_id)
            {
                record.session_id = Some(resolved_id);
                record.updated_at_secs = Utc::now().timestamp();
            }
        }

        self.persist_sync();
    }

    pub fn build_restored_block(
        session: &InterruptedAgentSession,
    ) -> crate::ai::blocklist::SerializedBlockListItem {
        build_recovery_serialized_block(session)
    }

    fn upsert_live_session(
        &mut self,
        terminal_view_id: EntityId,
        agent: RecoverableAgent,
        ctx: &mut ModelContext<Self>,
    ) {
        let Some(pane_uuid_hex) = self
            .pane_registry
            .get(&terminal_view_id)
            .map(|p| p.pane_uuid_hex.clone())
        else {
            return;
        };

        let session_ctx = CLIAgentSessionsModel::as_ref(ctx)
            .session(terminal_view_id)
            .map(|s| s.session_context.clone());

        let hook_session_id = session_ctx
            .as_ref()
            .and_then(|c| c.session_id.as_deref())
            .map(str::trim)
            .filter(|s| is_plausible_session_id(s))
            .map(str::to_owned);

        let summary = session_ctx.as_ref().and_then(|c| c.display_title());

        let (view_cwd, running_command) = self.read_terminal_context(terminal_view_id, ctx);
        let cwd = session_ctx
            .as_ref()
            .and_then(|c| c.cwd.clone())
            .filter(|s| !s.trim().is_empty())
            .or(view_cwd);

        let command_session_id = running_command
            .as_deref()
            .and_then(|cmd| agent.extract_session_id_from_command(cmd));

        let quick_session_id = hook_session_id.or(command_session_id);
        let now_secs = Utc::now().timestamp();

        let needs_async_resolve = match self.live_sessions.get_mut(&terminal_view_id) {
            Some(existing) if existing.agent == agent => {
                if let Some(id) = quick_session_id {
                    existing.session_id = Some(id);
                }
                if cwd.is_some() {
                    existing.cwd = cwd;
                }
                if summary.is_some() {
                    existing.summary = summary;
                }
                existing.updated_at_secs = now_secs;
                existing.session_id.is_none()
            }
            _ => {
                let needs_resolve = quick_session_id.is_none();
                self.live_sessions.insert(
                    terminal_view_id,
                    LiveAgentRecord {
                        pane_uuid_hex,
                        agent,
                        session_id: quick_session_id,
                        cwd,
                        summary,
                        started_at_secs: now_secs,
                        updated_at_secs: now_secs,
                    },
                );
                needs_resolve
            }
        };

        self.persist_async();

        if needs_async_resolve && !self.pending_resolves.contains_key(&terminal_view_id) {
            self.schedule_delayed_resolve(terminal_view_id, agent, ctx);
        }
    }

    fn schedule_delayed_resolve(
        &mut self,
        terminal_view_id: EntityId,
        agent: RecoverableAgent,
        ctx: &mut ModelContext<Self>,
    ) {
        self.next_resolve_generation = self.next_resolve_generation.wrapping_add(1);
        let generation = self.next_resolve_generation;

        let task = ctx.spawn_abortable(
            async move {
                Timer::after(DELAYED_RESOLVE_WAIT).await;
            },
            move |model, (), ctx| {
                let is_current = model
                    .pending_resolves
                    .get(&terminal_view_id)
                    .is_some_and(|pending| pending.generation == generation);
                if !is_current || model.terminating {
                    return;
                }
                let still_needs_resolve = model
                    .live_sessions
                    .get(&terminal_view_id)
                    .is_some_and(|rec| rec.agent == agent && rec.session_id.is_none());
                if !still_needs_resolve {
                    model.pending_resolves.remove(&terminal_view_id);
                    return;
                }

                let Some(req) = model.build_resolve_request(terminal_view_id, ctx) else {
                    model.pending_resolves.remove(&terminal_view_id);
                    return;
                };

                let resolve_task = ctx.spawn_abortable(
                    async move {
                        let (tx, rx) = tokio::sync::oneshot::channel();
                        let spawned = std::thread::Builder::new()
                            .name("warpx-agent-id-resolve".into())
                            .spawn(move || {
                                let _ = tx.send(resolve_session_id(&req));
                            });
                        match spawned {
                            Ok(_) => rx.await.ok().flatten(),
                            Err(_) => None,
                        }
                    },
                    move |model, resolved_id, _ctx| {
                        let is_still_current = model
                            .pending_resolves
                            .get(&terminal_view_id)
                            .is_some_and(|pending| pending.generation == generation);
                        if !is_still_current {
                            return;
                        }
                        model.pending_resolves.remove(&terminal_view_id);

                        if model.terminating {
                            return;
                        }
                        if let Some(id) = resolved_id
                            && let Some(record) = model.live_sessions.get_mut(&terminal_view_id)
                            && record.agent == agent
                            && record.session_id.is_none()
                        {
                            record.session_id = Some(id);
                            record.updated_at_secs = Utc::now().timestamp();
                            model.persist_async();
                        }
                    },
                    |_, _| {},
                );

                model.pending_resolves.insert(
                    terminal_view_id,
                    PendingResolve {
                        generation,
                        _task: resolve_task,
                    },
                );
            },
            |_, _| {},
        );

        self.pending_resolves.insert(
            terminal_view_id,
            PendingResolve {
                generation,
                _task: task,
            },
        );
    }

    fn build_resolve_request(
        &self,
        terminal_view_id: EntityId,
        ctx: &ModelContext<Self>,
    ) -> Option<ResolveSessionRequest> {
        let record = self.live_sessions.get(&terminal_view_id)?;
        let registered = self.pane_registry.get(&terminal_view_id)?;
        let shell_pid = registered
            .terminal_manager
            .upgrade(ctx)
            .and_then(|manager| manager.as_ref(ctx).pid());
        let (view_cwd, running_command) = self.read_terminal_context(terminal_view_id, ctx);
        let hook_session_id = CLIAgentSessionsModel::as_ref(ctx)
            .session(terminal_view_id)
            .and_then(|s| s.session_context.session_id.clone());

        Some(ResolveSessionRequest {
            agent: record.agent,
            hook_session_id,
            running_command,
            shell_pid,
            cwd: record.cwd.clone().or(view_cwd),
        })
    }

    fn read_terminal_context(
        &self,
        terminal_view_id: EntityId,
        ctx: &ModelContext<Self>,
    ) -> (Option<String>, Option<String>) {
        let Some(view) = self
            .pane_registry
            .get(&terminal_view_id)
            .and_then(|p| p.terminal_view.upgrade(ctx))
        else {
            return (None, None);
        };
        let view_ref = view.as_ref(ctx);
        let cwd = view_ref.pwd_if_local(ctx);
        let cmd = match view_ref.session_command_context(ctx) {
            CommandContext::RunningCommand { running_command } => Some(running_command),
            CommandContext::LastRunCommand {
                last_run_command, ..
            } => Some(last_run_command),
            CommandContext::RunningAIBlock { .. }
            | CommandContext::LastRunAIBlock { .. }
            | CommandContext::None => None,
        };
        (cwd, cmd)
    }

    fn current_fingerprint(&self) -> PersistFingerprint {
        let mut items: PersistFingerprint = self
            .live_sessions
            .values()
            .map(|r| {
                (
                    r.pane_uuid_hex.clone(),
                    r.agent,
                    r.session_id.clone(),
                    r.cwd.clone(),
                )
            })
            .collect();
        items.sort_by(|a, b| a.0.cmp(&b.0));
        items
    }

    fn snapshot_live_map(&self) -> BTreeMap<String, InterruptedAgentSession> {
        self.live_sessions
            .values()
            .map(|record| {
                (
                    record.pane_uuid_hex.clone(),
                    record.to_interrupted_session(self.current_pid),
                )
            })
            .collect()
    }

    fn persist_async(&mut self) {
        let Some(path) = self.store_path.clone() else {
            return;
        };
        let fingerprint = self.current_fingerprint();
        if self.last_persisted_fingerprint.as_ref() == Some(&fingerprint) {
            return;
        }
        self.last_persisted_fingerprint = Some(fingerprint);

        let current_pid = self.current_pid;
        let live_map = self.snapshot_live_map();
        let consumed = self.consumed_pane_uuids.clone();
        let _ = std::thread::Builder::new()
            .name("warpx-agent-recovery-save".into())
            .spawn(move || {
                let _ = sync_process_sessions(
                    &path,
                    current_pid,
                    &live_map,
                    &consumed,
                    is_process_alive,
                );
            });
    }

    fn persist_sync(&mut self) {
        let Some(path) = self.store_path.clone() else {
            return;
        };
        self.last_persisted_fingerprint = Some(self.current_fingerprint());
        let live_map = self.snapshot_live_map();
        let _ = sync_process_sessions(
            &path,
            self.current_pid,
            &live_map,
            &self.consumed_pane_uuids,
            is_process_alive,
        );
    }
}
