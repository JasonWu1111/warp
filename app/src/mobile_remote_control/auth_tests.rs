use super::{
    CodeLoginError, RemoteAuthStore, SESSION_COOKIE_NAME, build_clear_session_cookie,
    build_session_cookie, extract_session_cookie,
};

#[test]
fn pair_token_is_single_use_and_mints_valid_session() {
    let store = RemoteAuthStore::new();
    let token = store.current_pair_token();

    let session_id = store
        .consume_pair_token(&token)
        .expect("fresh pair token should be accepted");
    assert!(store.validate_session(&session_id));
    assert_eq!(store.active_session_count(), 1);

    // Replaying the same pair token must fail because it rotated on first use.
    assert!(store.consume_pair_token(&token).is_none());
    assert_ne!(store.current_pair_token(), token);
}

#[test]
fn access_code_login_accepts_whitespace_and_rate_limits_failures() {
    let store = RemoteAuthStore::new();
    let code = store.current_access_code();
    assert_eq!(code.len(), 6);

    let spaced = format!("{} {}", &code[..3], &code[3..]);
    let session = store
        .login_with_access_code(&spaced)
        .expect("valid code with spaces should succeed");
    assert!(store.validate_session(&session));

    for _ in 0..5 {
        assert_eq!(
            store.login_with_access_code("000000-wrong"),
            Err(CodeLoginError::InvalidCode)
        );
    }
    assert_eq!(
        store.login_with_access_code(&code),
        Err(CodeLoginError::RateLimited)
    );
}

#[test]
fn revoke_all_clears_sessions_and_bumps_revocation_epoch() {
    let store = RemoteAuthStore::new();
    let mut rx = store.subscribe_revocations();
    assert_eq!(*rx.borrow(), 0);

    let token = store.current_pair_token();
    let session_id = store.consume_pair_token(&token).unwrap();
    assert!(store.validate_session(&session_id));

    store.revoke_all();
    assert!(!store.validate_session(&session_id));
    assert_eq!(store.active_session_count(), 0);
    assert_eq!(*rx.borrow_and_update(), 1);
}

#[test]
fn cookie_parsing_and_formatting_roundtrip() {
    let cookie = build_session_cookie("abc123", true);
    assert!(cookie.contains(&format!("{SESSION_COOKIE_NAME}=abc123")));
    assert!(cookie.contains("HttpOnly"));
    assert!(cookie.contains("SameSite=Strict"));
    assert!(cookie.contains("Secure"));

    let header = format!("other=1; {SESSION_COOKIE_NAME}=abc123; theme=dark");
    assert_eq!(
        extract_session_cookie(Some(&header)).as_deref(),
        Some("abc123")
    );
    assert_eq!(extract_session_cookie(Some("other=1")), None);

    let cleared = build_clear_session_cookie(false);
    assert!(cleared.contains("Max-Age=0"));
    assert!(!cleared.contains("Secure"));
}
