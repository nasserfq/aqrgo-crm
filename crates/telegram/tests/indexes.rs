#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test: a failed step should fail the test"
)]

//! Draft and chat-state queries are served by indexes.

#[tokio::test]
async fn telegram_queries_use_indexes() {
    let pool = testkit::fresh_pool().await;
    common::db::migrate_module(&pool, telegram::SCHEMA, &telegram::MIGRATOR)
        .await
        .unwrap();
    testkit::assert_indexed(
        &pool,
        &[
            "SELECT data FROM telegram.drafts WHERE id = 1 AND owner_id = 1",
            "SELECT draft_id FROM telegram.chat_state WHERE channel = 'telegram' AND chat_id = 1",
            // The hourly sweep and account deletion.
            "DELETE FROM telegram.drafts WHERE created_at < now() - interval '7 days'",
            "DELETE FROM telegram.drafts WHERE owner_id = 1",
            "DELETE FROM telegram.seen_updates WHERE seen_at < now() - interval '7 days'",
            // What ON DELETE CASCADE runs for every deleted draft.
            "DELETE FROM telegram.chat_state WHERE draft_id = 1",
        ],
    )
    .await;
}
