use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::Duration;

use instant::Instant;
use rand::Rng as _;
use rand::rngs::OsRng;
use tokio::sync::watch;

pub const SESSION_COOKIE_NAME: &str = "warpx_rc_session";

const PAIR_TOKEN_TTL: Duration = Duration::from_secs(5 * 60);
const SESSION_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const MAX_ACTIVE_SESSIONS: usize = 32;
const RATE_LIMIT_WINDOW: Duration = Duration::from_secs(60);
const MAX_FAILED_CODE_ATTEMPTS: usize = 5;

#[derive(Clone)]
struct PairTokenRecord {
    token: String,
    expires_at: Instant,
}

#[derive(Clone)]
struct SessionRecord {
    expires_at: Instant,
}

struct AuthInner {
    pair_token: PairTokenRecord,
    access_code: String,
    sessions: HashMap<String, SessionRecord>,
    failed_code_attempts: VecDeque<Instant>,
    revocation_epoch: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeLoginError {
    InvalidCode,
    RateLimited,
}

pub struct RemoteAuthStore {
    inner: Mutex<AuthInner>,
    revocation_tx: watch::Sender<u64>,
}

impl Default for RemoteAuthStore {
    fn default() -> Self {
        Self::new()
    }
}

impl RemoteAuthStore {
    pub fn new() -> Self {
        let now = Instant::now();
        let (revocation_tx, _) = watch::channel(0u64);
        Self {
            inner: Mutex::new(AuthInner {
                pair_token: PairTokenRecord {
                    token: generate_hex_token(32),
                    expires_at: now + PAIR_TOKEN_TTL,
                },
                access_code: generate_access_code(),
                sessions: HashMap::new(),
                failed_code_attempts: VecDeque::new(),
                revocation_epoch: 0,
            }),
            revocation_tx,
        }
    }

    pub fn current_pair_token(&self) -> String {
        let mut inner = self.inner.lock().expect("auth mutex poisoned");
        let now = Instant::now();
        if inner.pair_token.expires_at <= now {
            inner.pair_token = PairTokenRecord {
                token: generate_hex_token(32),
                expires_at: now + PAIR_TOKEN_TTL,
            };
        }
        inner.pair_token.token.clone()
    }

    pub fn current_access_code(&self) -> String {
        self.inner
            .lock()
            .expect("auth mutex poisoned")
            .access_code
            .clone()
    }

    /// Generates a new pairing token and 6-digit access code without disconnecting
    /// already-authenticated sessions.
    pub fn rotate_pairing_credentials(&self) -> (String, String) {
        let mut inner = self.inner.lock().expect("auth mutex poisoned");
        let now = Instant::now();
        inner.pair_token = PairTokenRecord {
            token: generate_hex_token(32),
            expires_at: now + PAIR_TOKEN_TTL,
        };
        inner.access_code = generate_access_code();
        inner.failed_code_attempts.clear();
        (inner.pair_token.token.clone(), inner.access_code.clone())
    }

    /// Validates and consumes the single-use pairing token, rotating it immediately on success
    /// and returning a fresh session ID.
    pub fn consume_pair_token(&self, candidate: &str) -> Option<String> {
        let mut inner = self.inner.lock().expect("auth mutex poisoned");
        let now = Instant::now();
        if inner.pair_token.expires_at <= now {
            return None;
        }
        if !constant_time_eq(inner.pair_token.token.as_bytes(), candidate.as_bytes()) {
            return None;
        }
        // Single-use: rotate immediately so a leaked URL cannot be replayed.
        inner.pair_token = PairTokenRecord {
            token: generate_hex_token(32),
            expires_at: now + PAIR_TOKEN_TTL,
        };
        Some(insert_session(&mut inner.sessions, now))
    }

    /// Validates the 6-digit manual access code with per-minute brute-force rate limiting.
    pub fn login_with_access_code(&self, candidate: &str) -> Result<String, CodeLoginError> {
        let mut inner = self.inner.lock().expect("auth mutex poisoned");
        let now = Instant::now();
        prune_old_attempts(&mut inner.failed_code_attempts, now);
        if inner.failed_code_attempts.len() >= MAX_FAILED_CODE_ATTEMPTS {
            return Err(CodeLoginError::RateLimited);
        }

        let normalized: String = candidate.chars().filter(|ch| !ch.is_whitespace()).collect();
        if !constant_time_eq(inner.access_code.as_bytes(), normalized.as_bytes()) {
            inner.failed_code_attempts.push_back(now);
            return Err(CodeLoginError::InvalidCode);
        }

        inner.failed_code_attempts.clear();
        Ok(insert_session(&mut inner.sessions, now))
    }

    pub fn validate_session(&self, session_id: &str) -> bool {
        let mut inner = self.inner.lock().expect("auth mutex poisoned");
        let now = Instant::now();
        inner.sessions.retain(|_, record| record.expires_at > now);
        inner.sessions.contains_key(session_id)
    }

    pub fn logout_session(&self, session_id: &str) {
        let mut inner = self.inner.lock().expect("auth mutex poisoned");
        inner.sessions.remove(session_id);
    }

    pub fn active_session_count(&self) -> usize {
        let mut inner = self.inner.lock().expect("auth mutex poisoned");
        let now = Instant::now();
        inner.sessions.retain(|_, record| record.expires_at > now);
        inner.sessions.len()
    }

    /// Revokes all active sessions, rotates pairing credentials, and notifies all open streams.
    pub fn revoke_all(&self) {
        let mut inner = self.inner.lock().expect("auth mutex poisoned");
        let now = Instant::now();
        inner.sessions.clear();
        inner.pair_token = PairTokenRecord {
            token: generate_hex_token(32),
            expires_at: now + PAIR_TOKEN_TTL,
        };
        inner.access_code = generate_access_code();
        inner.failed_code_attempts.clear();
        inner.revocation_epoch = inner.revocation_epoch.wrapping_add(1);
        let _ = self.revocation_tx.send(inner.revocation_epoch);
    }

    pub fn subscribe_revocations(&self) -> watch::Receiver<u64> {
        self.revocation_tx.subscribe()
    }
}

pub fn extract_session_cookie(cookie_header: Option<&str>) -> Option<String> {
    let header = cookie_header?;
    for part in header.split(';') {
        let trimmed = part.trim();
        if let Some((name, value)) = trimmed.split_once('=')
            && name.trim() == SESSION_COOKIE_NAME
        {
            let value = value.trim();
            if !value.is_empty() {
                return Some(value.to_owned());
            }
        }
    }
    None
}

pub fn build_session_cookie(session_id: &str, secure: bool) -> String {
    let secure_attr = if secure { "; Secure" } else { "" };
    format!(
        "{SESSION_COOKIE_NAME}={session_id}; HttpOnly; Path=/; SameSite=Strict; Max-Age={}{secure_attr}",
        SESSION_TTL.as_secs()
    )
}

pub fn build_clear_session_cookie(secure: bool) -> String {
    let secure_attr = if secure { "; Secure" } else { "" };
    format!("{SESSION_COOKIE_NAME}=; HttpOnly; Path=/; SameSite=Strict; Max-Age=0{secure_attr}")
}

fn insert_session(sessions: &mut HashMap<String, SessionRecord>, now: Instant) -> String {
    sessions.retain(|_, record| record.expires_at > now);
    while sessions.len() >= MAX_ACTIVE_SESSIONS {
        if let Some(oldest_key) = sessions
            .iter()
            .min_by_key(|(_, record)| record.expires_at)
            .map(|(key, _)| key.clone())
        {
            sessions.remove(&oldest_key);
        } else {
            break;
        }
    }
    let session_id = generate_hex_token(32);
    sessions.insert(
        session_id.clone(),
        SessionRecord {
            expires_at: now + SESSION_TTL,
        },
    );
    session_id
}

fn prune_old_attempts(attempts: &mut VecDeque<Instant>, now: Instant) {
    while let Some(oldest) = attempts.front() {
        if now.duration_since(*oldest) >= RATE_LIMIT_WINDOW {
            attempts.pop_front();
        } else {
            break;
        }
    }
}

fn generate_hex_token(byte_len: usize) -> String {
    let mut bytes = vec![0u8; byte_len];
    OsRng.fill(bytes.as_mut_slice());
    hex::encode(bytes)
}

fn generate_access_code() -> String {
    let value: u32 = OsRng.gen_range(0..1_000_000);
    format!("{value:06}")
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&lhs, &rhs) in a.iter().zip(b.iter()) {
        diff |= lhs ^ rhs;
    }
    diff == 0
}

#[cfg(test)]
#[path = "auth_tests.rs"]
mod tests;
