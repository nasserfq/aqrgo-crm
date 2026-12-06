//! Test helpers: a fresh, empty Postgres database per test.
//! Set TEST_DATABASE_URL to a server where the user may CREATE DATABASE,
//! e.g. postgres://postgres@localhost:5433/postgres

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "test-only helper crate (dev-dependency): a failed database setup should abort the test loudly"
)]

use rand::Rng;
use sqlx::{postgres::PgPoolOptions, Connection, PgConnection, PgPool};

pub async fn fresh_pool() -> PgPool {
    let admin_url = std::env::var("TEST_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://postgres@localhost:5433/postgres".into());
    let name = format!("t_{:016x}", rand::thread_rng().gen::<u64>());
    let mut admin = PgConnection::connect(&admin_url)
        .await
        .expect("connect to TEST_DATABASE_URL");
    sqlx::query(&format!("CREATE DATABASE {name}"))
        .execute(&mut admin)
        .await
        .expect("create test db");
    let (base, _) = admin_url.rsplit_once('/').expect("url has a database part");
    PgPoolOptions::new()
        .max_connections(5)
        .connect(&format!("{base}/{name}"))
        .await
        .expect("connect to test db")
}

/// The query plan Postgres picks for `sql`, which is explained, not run.
/// Test tables are nearly empty, so the planner would always scan them
/// whole; sequential scans are priced out here so it picks any index that
/// fits, and a `Seq Scan` left in the plan means no index fits.
pub async fn plan(pool: &PgPool, sql: &str) -> String {
    let mut conn = pool.acquire().await.expect("acquire");
    sqlx::query("SET enable_seqscan = off")
        .execute(&mut *conn)
        .await
        .expect("disable seqscan");
    let lines: Vec<String> = sqlx::query_scalar(&format!("EXPLAIN {sql}"))
        .fetch_all(&mut *conn)
        .await
        .unwrap_or_else(|e| panic!("EXPLAIN {sql}: {e}"));
    sqlx::query("RESET enable_seqscan")
        .execute(&mut *conn)
        .await
        .expect("reset seqscan");
    lines.join("\n")
}

/// Panics unless every query in `sqls` can be answered without reading a
/// whole table.
pub async fn assert_indexed(pool: &PgPool, sqls: &[&str]) {
    for sql in sqls {
        let plan = plan(pool, sql).await;
        assert!(
            !plan.contains("Seq Scan"),
            "full table scan for:\n{sql}\n{plan}"
        );
    }
}
