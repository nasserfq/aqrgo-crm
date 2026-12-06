#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test: a failed step should fail the test"
)]

//! The seen-message table is swept by age without reading it whole.

#[tokio::test]
async fn whatsapp_queries_use_indexes() {
    let pool = testkit::fresh_pool().await;
    common::db::migrate_module(&pool, whatsapp::SCHEMA, &whatsapp::MIGRATOR)
        .await
        .unwrap();
    testkit::assert_indexed(
        &pool,
        &[
            "DELETE FROM whatsapp.seen_messages WHERE id = 'wamid.x'",
            "DELETE FROM whatsapp.seen_messages WHERE seen_at < now() - interval '7 days'",
        ],
    )
    .await;
}
