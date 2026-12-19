#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test: a failed step should fail the test"
)]

use std::sync::{Arc, Mutex};

use auth::{AuthConfig, AuthError, AuthService, Channel, CodeMailer, LinkOutcome};

#[derive(Default, Clone)]
struct Inbox(Arc<Mutex<Vec<(String, String)>>>);

#[async_trait::async_trait]
impl CodeMailer for Inbox {
    async fn send_login_code(&self, email: &str, code: &str) -> Result<(), String> {
        self.0
            .lock()
            .unwrap()
            .push((email.to_string(), code.to_string()));
        Ok(())
    }
}

impl Inbox {
    fn last_code(&self) -> String {
        self.0
            .lock()
            .unwrap()
            .last()
            .expect("an email was sent")
            .1
            .clone()
    }
    fn count(&self) -> usize {
        self.0.lock().unwrap().len()
    }
}

async fn setup(config: AuthConfig) -> (AuthService, Inbox) {
    let pool = testkit::fresh_pool().await;
    common::db::migrate_module(&pool, auth::SCHEMA, &auth::MIGRATOR)
        .await
        .unwrap();
    let inbox = Inbox::default();
    (
        AuthService::new(pool, Arc::new(inbox.clone()), config),
        inbox,
    )
}

#[tokio::test]
async fn emailed_code_signs_in_once_and_creates_the_account() {
    let (auth, inbox) = setup(AuthConfig::default()).await;
    auth.request_code(" Nasser@Example.com ").await.unwrap();

    let code = inbox.last_code();
    assert_eq!(code.len(), 6);
    assert!(code.chars().all(|c| c.is_ascii_digit()));

    let session = auth.verify_code("nasser@example.com", &code).await.unwrap();
    let user = auth
        .user_for_session(&session)
        .await
        .unwrap()
        .expect("signed in");
    assert_eq!(user.email, "nasser@example.com");

    // The same code cannot be used twice.
    assert!(matches!(
        auth.verify_code("nasser@example.com", &code).await,
        Err(AuthError::InvalidCode)
    ));
}

#[tokio::test]
async fn code_typed_with_arabic_digits_works() {
    let (auth, inbox) = setup(AuthConfig::default()).await;
    auth.request_code("a@example.com").await.unwrap();
    let arabic = common::digits::to_arabic_indic(&inbox.last_code());
    assert!(auth.verify_code("a@example.com", &arabic).await.is_ok());
}

#[tokio::test]
async fn wrong_codes_lock_the_code_after_five_tries() {
    let (auth, inbox) = setup(AuthConfig::default()).await;
    auth.request_code("a@example.com").await.unwrap();
    let real = inbox.last_code();
    let wrong = if real == "000000" { "111111" } else { "000000" };
    for _ in 0..5 {
        assert!(matches!(
            auth.verify_code("a@example.com", wrong).await,
            Err(AuthError::InvalidCode)
        ));
    }
    assert!(matches!(
        auth.verify_code("a@example.com", &real).await,
        Err(AuthError::TooManyAttempts)
    ));
}

#[tokio::test]
async fn a_new_code_replaces_the_old_one() {
    let (auth, inbox) = setup(AuthConfig::default()).await;
    auth.request_code("a@example.com").await.unwrap();
    let first = inbox.last_code();
    auth.request_code("a@example.com").await.unwrap();
    let second = inbox.last_code();
    if first != second {
        assert!(auth.verify_code("a@example.com", &first).await.is_err());
    }
    assert!(auth.verify_code("a@example.com", &second).await.is_ok());
}

#[tokio::test]
async fn code_requests_are_rate_limited() {
    let (auth, inbox) = setup(AuthConfig::default()).await;
    for _ in 0..5 {
        auth.request_code("a@example.com").await.unwrap();
    }
    assert!(matches!(
        auth.request_code("a@example.com").await,
        Err(AuthError::TooManyRequests)
    ));
    assert_eq!(inbox.count(), 5);
}

#[tokio::test]
async fn rejects_malformed_email() {
    let (auth, inbox) = setup(AuthConfig::default()).await;
    assert!(matches!(
        auth.request_code("not-an-email").await,
        Err(AuthError::InvalidEmail)
    ));
    assert_eq!(inbox.count(), 0);
}

#[tokio::test]
async fn allow_list_blocks_other_emails_without_revealing_it() {
    let config = AuthConfig {
        allowed_emails: vec!["boss@aqrgo.com".into()],
        ..Default::default()
    };
    let (auth, inbox) = setup(config).await;
    // Looks like success to the stranger, but no email is sent and no account is made.
    auth.request_code("stranger@example.com").await.unwrap();
    assert_eq!(inbox.count(), 0);
    assert!(matches!(
        auth.sign_in_verified_email("stranger@example.com", "x")
            .await,
        Err(AuthError::NotAllowed)
    ));
    auth.request_code("BOSS@aqrgo.com").await.unwrap();
    assert_eq!(inbox.count(), 1);
}

#[tokio::test]
async fn google_verified_email_signs_into_the_same_account() {
    let (auth, inbox) = setup(AuthConfig::default()).await;
    auth.request_code("a@example.com").await.unwrap();
    let s1 = auth
        .verify_code("a@example.com", &inbox.last_code())
        .await
        .unwrap();
    let s2 = auth
        .sign_in_verified_email("A@example.com", "Nasser")
        .await
        .unwrap();
    let u1 = auth.user_for_session(&s1).await.unwrap().unwrap();
    let u2 = auth.user_for_session(&s2).await.unwrap().unwrap();
    assert_eq!(u1.id, u2.id);
    assert_eq!(u2.name, "Nasser");
}

#[tokio::test]
async fn sign_out_ends_the_session() {
    let (auth, _) = setup(AuthConfig::default()).await;
    let s = auth
        .sign_in_verified_email("a@example.com", "A")
        .await
        .unwrap();
    auth.sign_out(&s).await.unwrap();
    assert!(auth.user_for_session(&s).await.unwrap().is_none());
    assert!(auth.user_for_session("garbage").await.unwrap().is_none());
}

#[tokio::test]
async fn one_telegram_account_per_user_via_link_token() {
    let (auth, _) = setup(AuthConfig::default()).await;
    let s = auth
        .sign_in_verified_email("a@example.com", "A")
        .await
        .unwrap();
    let user = auth.user_for_session(&s).await.unwrap().unwrap();

    let token = auth.create_link(user.id).await.unwrap();
    // A short code people can read: XXXX-XXXX, no look-alike characters.
    assert_eq!(token.len(), 9, "{token}");
    assert_eq!(&token[4..5], "-");
    assert!(token
        .chars()
        .filter(|c| *c != '-')
        .all(|c| "ABCDEFGHJKMNPQRSTUVWXYZ23456789".contains(c)));
    assert!(matches!(
        auth.redeem_link(Channel::Telegram, &token, 777).await.unwrap(),
        LinkOutcome::Linked(u) if u.id == user.id
    ));
    assert_eq!(
        auth.user_for(Channel::Telegram, 777)
            .await
            .unwrap()
            .unwrap()
            .id,
        user.id
    );
    // Tokens are single use.
    assert!(matches!(
        auth.redeem_link(Channel::Telegram, &token, 888)
            .await
            .unwrap(),
        LinkOutcome::Invalid
    ));

    // Linking a new Telegram account replaces the old one.
    let token2 = auth.create_link(user.id).await.unwrap();
    assert!(matches!(
        auth.redeem_link(Channel::Telegram, &token2, 999)
            .await
            .unwrap(),
        LinkOutcome::Linked(_)
    ));
    assert!(auth
        .user_for(Channel::Telegram, 777)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        auth.user_for(Channel::Telegram, 999)
            .await
            .unwrap()
            .unwrap()
            .id,
        user.id
    );
}

#[tokio::test]
async fn whatsapp_links_separately_from_telegram() {
    let (auth, _) = setup(AuthConfig::default()).await;
    let s = auth
        .sign_in_verified_email("a@example.com", "A")
        .await
        .unwrap();
    let user = auth.user_for_session(&s).await.unwrap().unwrap();
    let phone = 966_500_000_001;

    assert!(!auth.linked(Channel::WhatsApp, user.id).await.unwrap());
    let token = auth.create_link(user.id).await.unwrap();
    // Typed by hand, the code still works in lower case or without the dash.
    let typed = token.to_lowercase().replace('-', "");
    assert!(matches!(
        auth.redeem_link(Channel::WhatsApp, &typed, phone)
            .await
            .unwrap(),
        LinkOutcome::Linked(_)
    ));
    assert!(auth.linked(Channel::WhatsApp, user.id).await.unwrap());
    assert!(!auth.linked(Channel::Telegram, user.id).await.unwrap());
    assert_eq!(
        auth.user_for(Channel::WhatsApp, phone)
            .await
            .unwrap()
            .unwrap()
            .id,
        user.id
    );
    assert!(
        auth.user_for(Channel::Telegram, phone)
            .await
            .unwrap()
            .is_none(),
        "a phone number is not a Telegram id"
    );

    auth.unlink(Channel::WhatsApp, user.id).await.unwrap();
    assert!(auth
        .user_for(Channel::WhatsApp, phone)
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn a_burst_of_parallel_guesses_still_gets_only_five_tries() {
    let (auth, inbox) = setup(AuthConfig::default()).await;
    auth.request_code("a@example.com").await.unwrap();
    let wrong = if inbox.last_code() == "000000" {
        "111111"
    } else {
        "000000"
    };
    let mut handles = Vec::new();
    for _ in 0..20 {
        let auth = auth.clone();
        handles.push(tokio::spawn(async move {
            auth.verify_code("a@example.com", wrong).await
        }));
    }
    let mut checked = 0;
    for h in handles {
        if matches!(h.await.unwrap(), Err(AuthError::InvalidCode)) {
            checked += 1;
        }
    }
    assert!(checked <= 5, "{checked} guesses were checked");
}

#[tokio::test]
async fn removing_an_email_from_the_allow_list_ends_its_sessions() {
    let pool = testkit::fresh_pool().await;
    common::db::migrate_module(&pool, auth::SCHEMA, &auth::MIGRATOR)
        .await
        .unwrap();
    let open = AuthService::new(
        pool.clone(),
        Arc::new(Inbox::default()),
        AuthConfig::default(),
    );
    let session = open
        .sign_in_verified_email("old@example.com", "x")
        .await
        .unwrap();

    let restricted = AuthService::new(
        pool,
        Arc::new(Inbox::default()),
        AuthConfig {
            allowed_emails: vec!["boss@aqrgo.com".into()],
            ..Default::default()
        },
    );
    assert!(restricted
        .user_for_session(&session)
        .await
        .unwrap()
        .is_none());
}

#[test]
fn login_code_email_is_branded_arabic_html_with_a_text_fallback() {
    let email = auth::login_code_email("nasser@example.com", "694953", "https://aqrgo.com");
    assert_eq!(email.to, "nasser@example.com");
    assert!(email.subject.contains("694953"));
    assert!(
        email.text.contains("694953"),
        "plain-text fallback keeps the code"
    );
    let html = email.html.expect("html body");
    assert!(html.contains(r#"dir="rtl""#));
    assert!(html.contains("694953"));
    assert!(
        html.contains("https://aqrgo.com/static/logo.png"),
        "logo is an absolute URL"
    );
    assert!(!html.contains("—"), "no em-dashes");
}

#[tokio::test]
async fn a_session_in_use_stays_signed_in_until_sign_out() {
    let pool = testkit::fresh_pool().await;
    common::db::migrate_module(&pool, auth::SCHEMA, &auth::MIGRATOR)
        .await
        .unwrap();
    let auth = AuthService::new(
        pool.clone(),
        Arc::new(Inbox::default()),
        AuthConfig::default(),
    );
    let session = auth
        .sign_in_verified_email("nasser@example.com", "Nasser")
        .await
        .unwrap();

    // Pretend the session was made long ago: one day left.
    sqlx::query("UPDATE auth.sessions SET expires_at = now() + interval '1 day'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(auth.user_for_session(&session).await.unwrap().is_some());

    // Using it pushed the expiry a full SESSION_DAYS out again.
    let left: f64 = sqlx::query_scalar(
        "SELECT extract(epoch FROM expires_at - now())::float8 / 86400 FROM auth.sessions",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        left > f64::from(auth::SESSION_DAYS) - 0.1,
        "expiry slid forward, {left} days left"
    );

    // A session left unused past its expiry is gone.
    sqlx::query("UPDATE auth.sessions SET expires_at = now() - interval '1 minute'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(auth.user_for_session(&session).await.unwrap().is_none());
}

#[tokio::test]
async fn the_app_review_login_uses_a_fixed_code_and_sends_no_email() {
    assert!(
        auth::ReviewLogin::new("review@aqrgo.com", "12345").is_none(),
        "short codes are refused"
    );
    let (auth, inbox) = setup(AuthConfig {
        review_login: auth::ReviewLogin::new("Review@aqrgo.com", "1234567890"),
        ..Default::default()
    })
    .await;

    auth.request_code("review@aqrgo.com").await.unwrap();
    assert_eq!(inbox.count(), 0, "no email for the review login");
    assert!(matches!(
        auth.verify_code("review@aqrgo.com", "0000000000").await,
        Err(AuthError::InvalidCode)
    ));
    let session = auth
        .verify_code("review@aqrgo.com", "١٢٣٤٥٦٧٨٩٠")
        .await
        .unwrap();
    let user = auth.user_for_session(&session).await.unwrap().unwrap();
    assert_eq!(user.email, "review@aqrgo.com");

    // Everyone else still gets an emailed code.
    auth.request_code("nasser@example.com").await.unwrap();
    assert_eq!(inbox.count(), 1);
}

mod app_handoff {
    use auth::handoff::AppHandoff;
    use sha2::{Digest, Sha256};

    fn challenge(verifier: &str) -> String {
        hex::encode(Sha256::digest(verifier.as_bytes()))
    }

    async fn pool_and_user() -> (sqlx::PgPool, i64) {
        let pool = testkit::fresh_pool().await;
        common::db::migrate_module(&pool, auth::SCHEMA, &auth::MIGRATOR)
            .await
            .unwrap();
        let user_id: i64 = sqlx::query_scalar(
            "INSERT INTO auth.users (email) VALUES ('handoff@example.com') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        (pool, user_id)
    }

    #[tokio::test]
    async fn a_code_survives_a_restart_and_works_once() {
        let (pool, user_id) = pool_and_user().await;
        let code = AppHandoff::new(pool.clone())
            .issue(user_id, challenge("secret-verifier"))
            .await
            .unwrap();
        // A new server process (after a deploy) still knows the code.
        let after_restart = AppHandoff::new(pool);
        assert_eq!(
            after_restart
                .redeem(&code, "secret-verifier")
                .await
                .unwrap(),
            Some(user_id)
        );
        assert_eq!(
            after_restart
                .redeem(&code, "secret-verifier")
                .await
                .unwrap(),
            None,
            "one use only"
        );
    }

    #[tokio::test]
    async fn a_wrong_verifier_burns_the_code() {
        let (pool, user_id) = pool_and_user().await;
        let h = AppHandoff::new(pool);
        let code = h
            .issue(user_id, challenge("secret-verifier"))
            .await
            .unwrap();
        assert_eq!(h.redeem(&code, "guess").await.unwrap(), None);
        assert_eq!(h.redeem(&code, "secret-verifier").await.unwrap(), None);
        assert_eq!(h.redeem("nope", "secret-verifier").await.unwrap(), None);
    }
}

#[tokio::test]
async fn a_chat_linked_to_one_account_is_not_moved_by_another_accounts_link() {
    let (auth, _) = setup(AuthConfig::default()).await;
    let victim = auth
        .sign_in_verified_email("victim@example.com", "V")
        .await
        .unwrap();
    let victim = auth.user_for_session(&victim).await.unwrap().unwrap();
    let attacker = auth
        .sign_in_verified_email("attacker@example.com", "A")
        .await
        .unwrap();
    let attacker = auth.user_for_session(&attacker).await.unwrap().unwrap();

    let token = auth.create_link(victim.id).await.unwrap();
    assert!(matches!(
        auth.redeem_link(Channel::Telegram, &token, 777).await.unwrap(),
        LinkOutcome::Linked(u) if u.id == victim.id
    ));

    // The victim taps a link the attacker made: refused, naming the account
    // the chat already belongs to, and the chat stays with the victim.
    let hostile = auth.create_link(attacker.id).await.unwrap();
    match auth
        .redeem_link(Channel::Telegram, &hostile, 777)
        .await
        .unwrap()
    {
        LinkOutcome::LinkedElsewhere { email } => assert_eq!(email, "victim@example.com"),
        other => panic!("expected LinkedElsewhere, got {other:?}"),
    }
    assert_eq!(
        auth.user_for(Channel::Telegram, 777)
            .await
            .unwrap()
            .unwrap()
            .id,
        victim.id
    );
    assert!(!auth.linked(Channel::Telegram, attacker.id).await.unwrap());

    // Once the chat is unlinked from its account, the same link works.
    auth.unlink(Channel::Telegram, victim.id).await.unwrap();
    assert!(matches!(
        auth.redeem_link(Channel::Telegram, &hostile, 777).await.unwrap(),
        LinkOutcome::Linked(u) if u.id == attacker.id
    ));

    // Re-linking a chat to the account it already belongs to is fine.
    let again = auth.create_link(attacker.id).await.unwrap();
    assert!(matches!(
        auth.redeem_link(Channel::Telegram, &again, 777).await.unwrap(),
        LinkOutcome::Linked(u) if u.id == attacker.id
    ));
}

#[tokio::test]
async fn twenty_wrong_codes_in_a_day_stop_new_codes_for_that_email() {
    let (auth, inbox) = setup(AuthConfig::default()).await;
    for _ in 0..4 {
        auth.request_code("a@example.com").await.unwrap();
        let real = inbox.last_code();
        let wrong = if real == "000000" { "111111" } else { "000000" };
        for _ in 0..5 {
            assert!(auth.verify_code("a@example.com", wrong).await.is_err());
        }
    }
    assert!(matches!(
        auth.request_code("a@example.com").await,
        Err(AuthError::LockedForToday)
    ));
    assert_eq!(inbox.count(), 4, "no more codes emailed today");
    // Other emails are not affected.
    auth.request_code("b@example.com").await.unwrap();
}

#[tokio::test]
async fn a_valid_code_is_refused_once_the_days_wrong_tries_are_used_up() {
    let pool = testkit::fresh_pool().await;
    common::db::migrate_module(&pool, auth::SCHEMA, &auth::MIGRATOR)
        .await
        .unwrap();
    let inbox = Inbox::default();
    let auth = AuthService::new(pool.clone(), Arc::new(inbox.clone()), AuthConfig::default());

    // Earlier today someone guessed wrong 20 times on older codes.
    sqlx::query(
        "INSERT INTO auth.login_codes (email, code_hash, attempts, failures, expires_at, used_at)
         VALUES ('a@example.com', 'x', 5, 5, now(), now()),
                ('a@example.com', 'x', 5, 5, now(), now()),
                ('a@example.com', 'x', 5, 5, now(), now()),
                ('a@example.com', 'x', 5, 5, now(), now())",
    )
    .execute(&pool)
    .await
    .unwrap();
    // A code issued just before the cap is no longer accepted.
    sqlx::query("UPDATE auth.login_codes SET failures = 4 WHERE id = 1")
        .execute(&pool)
        .await
        .unwrap();
    auth.request_code("a@example.com").await.unwrap();
    let code = inbox.last_code();
    let wrong = if code == "000000" { "111111" } else { "000000" };
    assert!(matches!(
        auth.verify_code("a@example.com", wrong).await,
        Err(AuthError::InvalidCode)
    ));
    assert!(matches!(
        auth.verify_code("a@example.com", &code).await,
        Err(AuthError::LockedForToday)
    ));

    // Failures older than a day no longer count.
    sqlx::query("UPDATE auth.login_codes SET created_at = now() - interval '25 hours'")
        .execute(&pool)
        .await
        .unwrap();
    auth.request_code("a@example.com").await.unwrap();
    let code = inbox.last_code();
    assert!(auth.verify_code("a@example.com", &code).await.is_ok());
}

#[tokio::test]
async fn a_linked_sign_in_email_opens_the_account_it_was_linked_to() {
    let (auth, inbox) = setup(AuthConfig::default()).await;
    let session = auth
        .sign_in_verified_email("nasser@example.com", "ناصر")
        .await
        .unwrap();
    let me = auth.user_for_session(&session).await.unwrap().unwrap();

    // An Apple relay address that already made its own empty account.
    let relay = auth
        .sign_in_verified_email("abc@privaterelay.appleid.com", "")
        .await
        .unwrap();
    let relay_user = auth.user_for_session(&relay).await.unwrap().unwrap();
    assert_ne!(relay_user.id, me.id);

    auth.add_sign_in_email(me.id, " ABC@privaterelay.appleid.com ")
        .await
        .unwrap();
    // Linking your own main email is a no-op, not an error.
    auth.add_sign_in_email(me.id, "nasser@example.com")
        .await
        .unwrap();

    let s = auth
        .sign_in_verified_email("abc@privaterelay.appleid.com", "")
        .await
        .unwrap();
    assert_eq!(auth.user_for_session(&s).await.unwrap().unwrap().id, me.id);

    auth.request_code("abc@privaterelay.appleid.com")
        .await
        .unwrap();
    let s = auth
        .verify_code("abc@privaterelay.appleid.com", &inbox.last_code())
        .await
        .unwrap();
    let user = auth.user_for_session(&s).await.unwrap().unwrap();
    assert_eq!(user.id, me.id);
    assert_eq!(user.email, "nasser@example.com");
}

#[tokio::test]
async fn review_login_and_linked_relay_work_with_allowed_emails() {
    let (auth, _) = setup(AuthConfig {
        allowed_emails: vec!["nasser@example.com".into()],
        review_login: auth::ReviewLogin::new("review@aqrgo.com", "1234567890"),
    })
    .await;
    let rev_sess = auth
        .verify_code("review@aqrgo.com", "1234567890")
        .await
        .unwrap();
    assert_eq!(
        auth.user_for_session(&rev_sess)
            .await
            .unwrap()
            .expect("review session valid")
            .email,
        "review@aqrgo.com"
    );

    let main_sess = auth
        .sign_in_verified_email("nasser@example.com", "ناصر")
        .await
        .unwrap();
    let me = auth.user_for_session(&main_sess).await.unwrap().unwrap();
    auth.add_sign_in_email(me.id, "relay@privaterelay.appleid.com")
        .await
        .unwrap();
    let relay_sess = auth
        .sign_in_verified_email("relay@privaterelay.appleid.com", "")
        .await
        .unwrap();
    assert_eq!(
        auth.user_for_session(&relay_sess)
            .await
            .unwrap()
            .unwrap()
            .id,
        me.id
    );
}

#[tokio::test]
async fn retention_sweep_drops_old_codes_and_expired_sessions_only() {
    let pool = testkit::fresh_pool().await;
    common::db::migrate_module(&pool, auth::SCHEMA, &auth::MIGRATOR)
        .await
        .unwrap();
    let inbox = Inbox::default();
    let auth = AuthService::new(pool.clone(), Arc::new(inbox.clone()), AuthConfig::default());

    // Someone asked for a code three days ago and never used it.
    auth.request_code("stranger@example.com").await.unwrap();
    sqlx::query("UPDATE auth.login_codes SET created_at = now() - interval '3 days'")
        .execute(&pool)
        .await
        .unwrap();
    // A fresh code, a live session and an expired one.
    auth.request_code("nasser@example.com").await.unwrap();
    let live = auth
        .verify_code("nasser@example.com", &inbox.last_code())
        .await
        .unwrap();
    let user = auth.user_for_session(&live).await.unwrap().unwrap();
    let old = auth.issue_session(user.id).await.unwrap();
    sqlx::query(
        "UPDATE auth.sessions SET expires_at = now() - interval '1 minute'
          WHERE token_hash = encode(sha256(convert_to($1, 'UTF8')), 'hex')",
    )
    .bind(&old)
    .execute(&pool)
    .await
    .unwrap();

    auth.cleanup().await.unwrap();

    let stranger: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM auth.login_codes WHERE email = 'stranger@example.com'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(stranger, 0, "an unused code from days ago is gone");
    let recent: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM auth.login_codes WHERE email = 'nasser@example.com'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(recent, 1, "today's code stays for the lockout count");
    assert!(auth.user_for_session(&live).await.unwrap().is_some());
    assert!(auth.user_for_session(&old).await.unwrap().is_none());
    let sessions: i64 = sqlx::query_scalar("SELECT count(*) FROM auth.sessions")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(sessions, 1, "the expired session row is deleted");
}

#[tokio::test]
async fn account_record_holds_what_the_account_keeps_and_names_can_be_corrected() {
    let (auth, inbox) = setup(AuthConfig::default()).await;
    auth.request_code("nasser@example.com").await.unwrap();
    let token = auth
        .verify_code("nasser@example.com", &inbox.last_code())
        .await
        .unwrap();
    let user = auth.user_for_session(&token).await.unwrap().unwrap();

    auth.rename(user.id, "  ناصر  ").await.unwrap();
    let record = auth.account_record(user.id).await.unwrap().unwrap();
    assert_eq!(record.email, "nasser@example.com");
    assert_eq!(record.name, "ناصر");
    assert_eq!(record.active_sessions, 1);
    assert!(record.telegram_id.is_none());

    let json = serde_json::to_string(&record).unwrap();
    assert!(!json.contains(&token), "no session token in the export");

    auth.delete_user(user.id).await.unwrap();
    assert!(auth.account_record(user.id).await.unwrap().is_none());
}
