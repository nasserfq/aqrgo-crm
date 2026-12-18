#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test: a failed step should fail the test"
)]

//! The table page keeps each office's built rows and reuses them until a row
//! in that office changes. These tests pin what must never go wrong with it:
//! a change shows on the very next load, and nobody ever sees another office's
//! rows or another person's name.

use axum::{
    body::Body,
    http::{Request, StatusCode},
    middleware::{self, Next},
    Router,
};
use common::{CurrentUser, OfficeRole};
use http_body_util::BodyExt;
use listings::{ListingInput, ListingsService, Source, Status};
use tower::ServiceExt;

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

/// Office 1: owner 1 and agent 2. Office 5: owner 5 (a separate office).
fn person(id: i64) -> CurrentUser {
    match id {
        1 => CurrentUser::solo(1, "owner@x.sa", "أبو فهد"),
        2 => CurrentUser::solo(2, "agent@x.sa", "سلمان الوسيط").in_office(1, OfficeRole::Agent),
        5 => CurrentUser::solo(5, "other@x.sa", "مكتب آخر"),
        _ => panic!("unknown test person {id}"),
    }
}

/// The listings pages as one person, sharing one router (and one cache).
fn app(svc: &ListingsService) -> Router {
    listings::web::router(svc.clone()).layer(middleware::from_fn(
        |mut req: Request<Body>, next: Next| async move {
            let id: i64 = req
                .headers()
                .get("x-test-user")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse().ok())
                .unwrap();
            req.extensions_mut().insert(person(id));
            next.run(req).await
        },
    ))
}

async fn page(app: &Router, who: i64, uri: &str) -> String {
    let res = app
        .clone()
        .oneshot(
            Request::get(uri)
                .header("x-test-user", who.to_string())
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[tokio::test]
async fn a_new_row_shows_on_the_very_next_load() {
    let svc = service().await;
    let app = app(&svc);
    svc.create(&person(1), land("الملقا"), Source::Web)
        .await
        .unwrap();
    assert!(page(&app, 1, "/").await.contains("الملقا"));

    svc.create(&person(1), land("النرجس"), Source::Web)
        .await
        .unwrap();
    let after = page(&app, 1, "/").await;
    assert!(after.contains("النرجس"), "a cached page hid the new row");
    assert!(page(&app, 1, "/rows").await.contains("النرجس"));
}

#[tokio::test]
async fn edits_and_deletes_show_on_the_very_next_load() {
    let svc = service().await;
    let app = app(&svc);
    let row = svc
        .create(&person(1), land("الملقا"), Source::Web)
        .await
        .unwrap();
    assert!(page(&app, 1, "/").await.contains("الملقا"));

    svc.update(&person(1), row.id, land("حطين")).await.unwrap();
    let edited = page(&app, 1, "/").await;
    assert!(edited.contains("حطين") && !edited.contains("الملقا"));

    let mut sold = land("حطين");
    sold.status = Status::Sold;
    svc.update(&person(1), row.id, sold).await.unwrap();
    assert!(
        page(&app, 1, "/").await.contains(r#"data-count="1""#),
        "the counters above the table must follow the change"
    );

    svc.delete(&person(1), row.id).await.unwrap();
    assert!(!page(&app, 1, "/").await.contains("حطين"));
}

#[tokio::test]
async fn another_office_never_gets_this_offices_rows() {
    let svc = service().await;
    let app = app(&svc);
    svc.create(&person(1), land("الملقا"), Source::Web)
        .await
        .unwrap();
    svc.create(&person(5), land("العارض"), Source::Web)
        .await
        .unwrap();
    for _ in 0..2 {
        let mine = page(&app, 1, "/").await;
        let theirs = page(&app, 5, "/").await;
        assert!(mine.contains("الملقا") && !mine.contains("العارض"));
        assert!(theirs.contains("العارض") && !theirs.contains("الملقا"));
        assert!(!page(&app, 5, "/rows").await.contains("الملقا"));
    }
}

#[tokio::test]
async fn people_in_one_office_share_rows_but_each_sees_their_own_name() {
    let svc = service().await;
    let app = app(&svc);
    svc.create(&person(1), land("الملقا"), Source::Web)
        .await
        .unwrap();
    let owner = page(&app, 1, "/").await;
    let agent = page(&app, 2, "/").await;
    assert!(owner.contains("الملقا") && agent.contains("الملقا"));
    assert!(owner.contains("أبو فهد") && !owner.contains("سلمان الوسيط"));
    assert!(agent.contains("سلمان الوسيط") && !agent.contains(">أبو فهد<"));
}

#[tokio::test]
async fn search_and_status_filters_are_never_mixed_up() {
    let svc = service().await;
    let app = app(&svc);
    svc.create(&person(1), land("الملقا"), Source::Web)
        .await
        .unwrap();
    let mut sold = land("النرجس");
    sold.status = Status::Sold;
    svc.create(&person(1), sold, Source::Web).await.unwrap();
    for _ in 0..2 {
        let all = page(&app, 1, "/").await;
        assert!(all.contains("الملقا") && all.contains("النرجس"));
        let only_sold = page(&app, 1, "/?status=sold").await;
        assert!(only_sold.contains("النرجس") && !only_sold.contains("الملقا"));
        let search = page(&app, 1, "/rows?q=%D8%A7%D9%84%D9%85%D9%84%D9%82%D8%A7").await;
        assert!(search.contains("الملقا") && !search.contains("النرجس"));
    }
}

#[tokio::test]
async fn every_change_to_an_office_moves_its_version_on() {
    let svc = service().await;
    let v0 = svc.office_version(1).await.unwrap();
    let row = svc
        .create(&person(1), land("الملقا"), Source::Web)
        .await
        .unwrap();
    let v1 = svc.office_version(1).await.unwrap();
    svc.update(&person(1), row.id, land("حطين")).await.unwrap();
    let v2 = svc.office_version(1).await.unwrap();
    svc.delete(&person(1), row.id).await.unwrap();
    let v3 = svc.office_version(1).await.unwrap();
    assert!(v0 < v1 && v1 < v2 && v2 < v3, "{v0} {v1} {v2} {v3}");
    assert_eq!(
        svc.office_version(5).await.unwrap(),
        0,
        "other offices are untouched"
    );
}
