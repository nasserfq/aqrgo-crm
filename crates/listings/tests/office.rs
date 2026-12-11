#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test: a failed step should fail the test"
)]

//! Offices (teams): an owner and their agents share one table.

use common::CurrentUser;
use listings::{Filter, ListingInput, ListingsService, Source};

async fn service() -> ListingsService {
    let pool = testkit::fresh_pool().await;
    common::db::migrate_module(&pool, listings::SCHEMA, &listings::MIGRATOR)
        .await
        .unwrap();
    ListingsService::new(pool)
}

fn land(location: &str) -> ListingInput {
    ListingInput {
        offer_type: "أرض للبيع".into(),
        location: location.into(),
        ..Default::default()
    }
}

/// Office 1 is run by user 1; users 2 and 3 are its agents.
fn owner() -> CurrentUser {
    CurrentUser::solo(1, "owner@x.sa", "أبو فهد")
}
fn agent(id: i64) -> CurrentUser {
    CurrentUser::solo(id, format!("a{id}@x.sa"), format!("وسيط {id}"))
        .in_office(1, common::OfficeRole::Agent)
}

#[tokio::test]
async fn an_office_shares_one_table_and_one_running_number() {
    let svc = service().await;
    let a = svc
        .create(&owner(), land("الملقا"), Source::Web)
        .await
        .unwrap();
    let b = svc
        .create(&agent(2), land("النرجس"), Source::Telegram)
        .await
        .unwrap();
    let c = svc
        .create(&agent(3), land("حطين"), Source::Web)
        .await
        .unwrap();
    assert_eq!((a.ref_no, b.ref_no, c.ref_no), (1, 2, 3));

    for viewer in [owner(), agent(2), agent(3)] {
        let rows = svc.list(viewer.office, &Filter::default()).await.unwrap();
        assert_eq!(rows.len(), 3, "everyone in the office sees every row");
    }
    // The agent's own office (their id) stays empty while they work in office 1.
    assert!(svc.list(2, &Filter::default()).await.unwrap().is_empty());
}

#[tokio::test]
async fn each_row_remembers_who_added_it() {
    let svc = service().await;
    let row = svc
        .create(&agent(2), land("النرجس"), Source::Web)
        .await
        .unwrap();
    assert_eq!(row.added_by, 2);
    assert_eq!(row.added_by_name, "وسيط 2");
    let again = svc.get(1, row.id).await.unwrap().unwrap();
    assert_eq!(
        (again.added_by, again.added_by_name.as_str()),
        (2, "وسيط 2")
    );
}

#[tokio::test]
async fn agents_edit_and_delete_only_their_own_rows() {
    let svc = service().await;
    let theirs = svc
        .create(&agent(2), land("النرجس"), Source::Web)
        .await
        .unwrap();

    assert!(svc
        .update(&agent(3), theirs.id, land("مسروق"))
        .await
        .unwrap()
        .is_none());
    assert!(!svc.delete(&agent(3), theirs.id).await.unwrap());
    assert_eq!(
        svc.get(1, theirs.id).await.unwrap().unwrap().location,
        "النرجس"
    );

    let edited = svc
        .update(&agent(2), theirs.id, land("الياسمين"))
        .await
        .unwrap();
    assert_eq!(edited.unwrap().location, "الياسمين");
}

#[tokio::test]
async fn the_owner_edits_and_deletes_any_row_in_the_office() {
    let svc = service().await;
    let theirs = svc
        .create(&agent(2), land("النرجس"), Source::Web)
        .await
        .unwrap();
    let edited = svc
        .update(&owner(), theirs.id, land("العارض"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(edited.location, "العارض");
    assert_eq!(edited.added_by, 2, "editing doesn't change who added it");
    assert!(svc.delete(&owner(), theirs.id).await.unwrap());
}

#[tokio::test]
async fn nobody_outside_the_office_can_touch_its_rows() {
    let svc = service().await;
    let row = svc
        .create(&owner(), land("الملقا"), Source::Web)
        .await
        .unwrap();
    let stranger = CurrentUser::solo(9, "s@x.sa", "غريب");
    assert!(svc.get(stranger.office, row.id).await.unwrap().is_none());
    assert!(svc
        .update(&stranger, row.id, land("x"))
        .await
        .unwrap()
        .is_none());
    assert!(!svc.delete(&stranger, row.id).await.unwrap());
}

#[tokio::test]
async fn rows_saved_before_offices_count_as_added_by_their_owner() {
    let pool = testkit::fresh_pool().await;
    // Run every migration but the one that adds `added_by`, add an old row, then finish.
    sqlx::query("CREATE SCHEMA listings")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("SET search_path = listings")
        .execute(&pool)
        .await
        .unwrap();
    for name in [
        "0001_listings.sql",
        "0002_details.sql",
        "0003_whatsapp_source.sql",
        "0004_recent_idx.sql",
    ] {
        let sql =
            std::fs::read_to_string(format!("{}/migrations/{name}", env!("CARGO_MANIFEST_DIR")))
                .unwrap();
        sqlx::raw_sql(&format!("SET search_path = listings; {sql}"))
            .execute(&pool)
            .await
            .unwrap();
    }
    sqlx::query(
        "INSERT INTO listings.listings (owner_id, ref_no, listed_on) VALUES (7, 1, CURRENT_DATE)",
    )
    .execute(&pool)
    .await
    .unwrap();
    let sql = std::fs::read_to_string(format!(
        "{}/migrations/0005_offices.sql",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    sqlx::raw_sql(&format!("SET search_path = listings; {sql}"))
        .execute(&pool)
        .await
        .unwrap();
    let added_by: i64 = sqlx::query_scalar("SELECT added_by FROM listings.listings")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(added_by, 7);
}

#[tokio::test]
async fn postgres_itself_hides_other_offices_rows_even_without_a_filter() {
    let pool = testkit::fresh_pool().await;
    common::db::migrate_module(&pool, listings::SCHEMA, &listings::MIGRATOR)
        .await
        .unwrap();
    let svc = ListingsService::new(pool.clone());
    svc.create(&owner(), land("الملقا"), Source::Web)
        .await
        .unwrap();
    let other = CurrentUser::solo(9, "s@x.sa", "غريب");
    svc.create(&other, land("حطين"), Source::Web).await.unwrap();

    // A query that forgot its `WHERE office_id` still sees one office only.
    let mut tx = pool.begin().await.unwrap();
    listings::enter_office(&mut tx, 1).await.unwrap();
    let seen: Vec<String> = sqlx::query_scalar("SELECT location FROM listings.listings")
        .fetch_all(&mut *tx)
        .await
        .unwrap();
    assert_eq!(seen, vec!["الملقا".to_string()]);
    // Nor can it write into another office.
    let wrote = sqlx::query(
        "INSERT INTO listings.listings (office_id, added_by, ref_no, listed_on) VALUES (9, 1, 99, CURRENT_DATE)",
    )
    .execute(&mut *tx)
    .await;
    assert!(
        wrote.is_err(),
        "row-level security refuses another office's id"
    );
    drop(tx);

    // Without an office set, nothing is visible at all.
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL ROLE aqrgo_tenant")
        .execute(&mut *tx)
        .await
        .unwrap();
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM listings.listings")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(n, 0);
}
