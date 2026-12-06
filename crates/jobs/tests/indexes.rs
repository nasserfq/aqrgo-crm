#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test: a failed step should fail the test"
)]

//! The worker's polling and housekeeping never read the whole queue.

#[tokio::test]
async fn job_queries_use_indexes() {
    let pool = testkit::fresh_pool().await;
    common::db::migrate_module(&pool, jobs::SCHEMA, &jobs::MIGRATOR)
        .await
        .unwrap();
    testkit::assert_indexed(
        &pool,
        &[
            "SELECT id FROM jobs.jobs WHERE status = 'queued' AND run_at <= now()
             ORDER BY run_at, id FOR UPDATE SKIP LOCKED LIMIT 1",
            "UPDATE jobs.jobs SET status = 'queued', locked_at = NULL
             WHERE status = 'running' AND locked_at < now() - interval '15 minutes'",
            "DELETE FROM jobs.jobs WHERE status IN ('done', 'failed')
             AND updated_at < now() - interval '7 days'",
        ],
    )
    .await;
}
