#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test: a failed step should fail the test"
)]

//! Listing queries are served by indexes, already in the order they return.

#[tokio::test]
async fn listing_queries_use_indexes() {
    let pool = testkit::fresh_pool().await;
    common::db::migrate_module(&pool, listings::SCHEMA, &listings::MIGRATOR)
        .await
        .unwrap();
    testkit::assert_indexed(
        &pool,
        &[
            "SELECT id FROM listings.listings WHERE office_id = 1 AND status = 'available'
             ORDER BY listed_on DESC, id DESC LIMIT 2000",
            "SELECT COALESCE(MAX(ref_no), 0) + 1 FROM listings.listings WHERE office_id = 1",
            "SELECT id FROM listings.listings WHERE id = 1 AND office_id = 1",
            "DELETE FROM listings.listings WHERE office_id = 1",
        ],
    )
    .await;
}

#[tokio::test]
async fn recent_rows_come_straight_from_an_index() {
    let pool = testkit::fresh_pool().await;
    common::db::migrate_module(&pool, listings::SCHEMA, &listings::MIGRATOR)
        .await
        .unwrap();
    // The bot's "latest rows" reply: newest first, without sorting all the
    // owner's rows to take five.
    let plan = testkit::plan(
        &pool,
        "SELECT id FROM listings.listings WHERE office_id = 1 ORDER BY id DESC LIMIT 5",
    )
    .await;
    assert!(
        !plan.contains("Seq Scan") && !plan.contains("Sort"),
        "{plan}"
    );
}
