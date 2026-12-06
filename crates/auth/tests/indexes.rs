#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test: a failed step should fail the test"
)]

//! Every hot or growing query in the auth schema is served by an index.

#[tokio::test]
async fn auth_queries_use_indexes() {
    let pool = testkit::fresh_pool().await;
    common::db::migrate_module(&pool, auth::SCHEMA, &auth::MIGRATOR)
        .await
        .unwrap();
    testkit::assert_indexed(
        &pool,
        &[
            // Every signed-in request.
            "SELECT u.id FROM auth.sessions s JOIN auth.users u ON u.id = s.user_id
             WHERE s.token_hash = 'x' AND s.expires_at > now()",
            "SELECT id FROM auth.login_codes WHERE email = 'a@b.c' AND used_at IS NULL
             AND expires_at > now() ORDER BY created_at DESC LIMIT 1",
            "SELECT id FROM auth.users WHERE telegram_id = 1",
            "SELECT id FROM auth.users WHERE whatsapp_id = 1",
            // What ON DELETE CASCADE runs when an account is deleted.
            "DELETE FROM auth.sessions WHERE user_id = 1",
            "DELETE FROM auth.telegram_link_tokens WHERE user_id = 1",
            "DELETE FROM auth.sign_in_emails WHERE user_id = 1",
            "DELETE FROM auth.app_handoffs WHERE user_id = 1",
        ],
    )
    .await;
}
