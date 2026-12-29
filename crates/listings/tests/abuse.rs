#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test: a failed step should fail the test"
)]

//! What a person trying to break the table can do from the browser: press
//! Save twice (or Back and Save again), paste a whole novel into a field, edit
//! one row in two tabs, save a row another tab deleted, or type a broken link.
//! None of these may duplicate a row, lose typed text silently, or show
//! English error text.

use axum::{
    body::Body,
    http::{header, Request, StatusCode},
    middleware::{self, Next},
    Router,
};
use common::{CurrentUser, OfficeRole};
use http_body_util::BodyExt;
use listings::{Filter, ListingInput, ListingsService, Source};
use tower::ServiceExt;

async fn service() -> ListingsService {
    let pool = testkit::fresh_pool().await;
    common::db::migrate_module(&pool, listings::SCHEMA, &listings::MIGRATOR)
        .await
        .unwrap();
    ListingsService::new(pool)
}

/// Office 1: owner 1 and agent 2.
fn person(id: i64) -> CurrentUser {
    match id {
        1 => CurrentUser::solo(1, "owner@x.sa", "أبو فهد"),
        2 => CurrentUser::solo(2, "agent@x.sa", "سلمان").in_office(1, OfficeRole::Agent),
        _ => panic!("unknown test person {id}"),
    }
}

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

async fn send(app: &Router, req: Request<Body>) -> (StatusCode, String) {
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

async fn get(app: &Router, uri: &str) -> (StatusCode, String) {
    send(
        app,
        Request::get(uri)
            .header("x-test-user", "1")
            .body(Body::empty())
            .unwrap(),
    )
    .await
}

async fn post(app: &Router, who: i64, uri: &str, form: &[(&str, &str)]) -> (StatusCode, String) {
    let body = form_urlencoded::Serializer::new(String::new())
        .extend_pairs(form)
        .finish();
    send(
        app,
        Request::post(uri)
            .header("x-test-user", who.to_string())
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(body))
            .unwrap(),
    )
    .await
}

/// The value of `<input name=…>` (or the first one) in a rendered form.
fn hidden(html: &str, name: &str) -> String {
    let at = html
        .find(&format!("name=\"{name}\""))
        .unwrap_or_else(|| panic!("no {name} in the form"));
    let rest = &html[at..];
    let v = rest.find("value=\"").unwrap() + 7;
    rest[v..v + rest[v..].find('"').unwrap()].to_string()
}

async fn count(svc: &ListingsService) -> usize {
    svc.list_all(1, &Filter::default()).await.unwrap().len()
}

#[tokio::test]
async fn back_and_save_again_does_not_add_the_row_twice() {
    let svc = service().await;
    let app = app(&svc);
    let (_, form) = get(&app, "/listings/new").await;
    let key = hidden(&form, "form_key");
    assert!(key.len() >= 16, "the new-row form carries a one-time key");

    let fields = [("form_key", key.as_str()), ("offer_type", "أرض للبيع")];
    let (first, _) = post(&app, 1, "/listings/new", &fields).await;
    let (second, _) = post(&app, 1, "/listings/new", &fields).await;
    assert_eq!(first, StatusCode::SEE_OTHER);
    assert_eq!(second, StatusCode::SEE_OTHER);
    assert_eq!(
        count(&svc).await,
        1,
        "the same form saved twice made two rows"
    );

    // A fresh form is a fresh row.
    let (_, form) = get(&app, "/listings/new").await;
    let other = hidden(&form, "form_key");
    assert_ne!(other, key);
    post(
        &app,
        1,
        "/listings/new",
        &[("form_key", other.as_str()), ("offer_type", "شقة")],
    )
    .await;
    assert_eq!(count(&svc).await, 2);
}

#[tokio::test]
async fn the_same_form_key_is_one_row_even_when_both_saves_race() {
    let svc = service().await;
    let by = person(1);
    let input = ListingInput {
        offer_type: "فيلا".into(),
        ..Default::default()
    };
    let (a, b) = tokio::join!(
        svc.create_once(&by, input.clone(), Source::Web, "k-123456789abcdef"),
        svc.create_once(&by, input.clone(), Source::Web, "k-123456789abcdef"),
    );
    assert_eq!(a.unwrap().id, b.unwrap().id);
    assert_eq!(count(&svc).await, 1);
}

#[tokio::test]
async fn a_novel_pasted_into_a_field_is_cut_to_the_field_limit() {
    let svc = service().await;
    let novel = "كلمة ".repeat(50_000);
    let row = svc
        .create(
            &person(1),
            ListingInput {
                offer_type: novel.clone(),
                details: novel.clone(),
                ..Default::default()
            },
            Source::Telegram,
        )
        .await
        .unwrap();
    assert!(row.offer_type.chars().count() <= listings::SHORT_FIELD_MAX);
    assert!(row.details.chars().count() <= listings::LONG_FIELD_MAX);
    assert!(row.details.starts_with("كلمة كلمة"));

    // The form says so before anyone types too much.
    let app = app(&svc);
    let (_, form) = get(&app, "/listings/new").await;
    assert!(form.contains(&format!("maxlength=\"{}\"", listings::SHORT_FIELD_MAX)));
    assert!(form.contains(&format!("maxlength=\"{}\"", listings::LONG_FIELD_MAX)));
}

#[tokio::test]
async fn a_save_from_a_stale_tab_does_not_overwrite_a_newer_one() {
    let svc = service().await;
    let app = app(&svc);
    let row = svc
        .create(
            &person(1),
            ListingInput {
                offer_type: "أرض".into(),
                ..Default::default()
            },
            Source::Web,
        )
        .await
        .unwrap();
    let uri = format!("/listings/{}", row.id);
    // Two tabs open the same row.
    let (_, tab_a) = get(&app, &uri).await;
    let (_, tab_b) = get(&app, &uri).await;
    let seen_a = hidden(&tab_a, "seen");
    let seen_b = hidden(&tab_b, "seen");

    let (st, _) = post(
        &app,
        1,
        &uri,
        &[("seen", &seen_a), ("offer_type", "أرض"), ("price", "111")],
    )
    .await;
    assert_eq!(st, StatusCode::SEE_OTHER);

    // Tab B still shows the old row: its save is stopped, its text kept.
    let (st, page) = post(
        &app,
        1,
        &uri,
        &[("seen", &seen_b), ("offer_type", "أرض"), ("price", "222")],
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert!(
        page.contains("تغيّر هذا العرض"),
        "explains why it was not saved"
    );
    assert!(page.contains("value=\"222\""), "keeps what tab B typed");
    assert!(page.contains("111"), "shows what was saved meanwhile");
    assert_eq!(svc.get(1, row.id).await.unwrap().unwrap().price, "111");

    // Saving again from that page (now up to date) goes through.
    let fresh = hidden(&page, "seen");
    let (st, _) = post(
        &app,
        1,
        &uri,
        &[("seen", &fresh), ("offer_type", "أرض"), ("price", "222")],
    )
    .await;
    assert_eq!(st, StatusCode::SEE_OTHER);
    assert_eq!(svc.get(1, row.id).await.unwrap().unwrap().price, "222");
}

#[tokio::test]
async fn saving_a_row_deleted_in_another_tab_keeps_the_typed_text() {
    let svc = service().await;
    let app = app(&svc);
    let row = svc
        .create(
            &person(1),
            ListingInput {
                offer_type: "أرض".into(),
                ..Default::default()
            },
            Source::Web,
        )
        .await
        .unwrap();
    let uri = format!("/listings/{}", row.id);
    let (_, tab) = get(&app, &uri).await;
    let seen = hidden(&tab, "seen");
    assert!(svc.delete(&person(1), row.id).await.unwrap());

    let (st, page) = post(
        &app,
        1,
        &uri,
        &[("seen", &seen), ("offer_type", "أرض"), ("price", "999")],
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert!(page.contains("حُذف هذا العرض"), "says the row is gone");
    assert!(page.contains("value=\"999\""), "keeps what was typed");
    assert!(
        page.contains("action=\"/listings/new\""),
        "offers to save it as a new row"
    );
    assert!(page.contains("name=\"form_key\""));
}

#[tokio::test]
async fn an_agent_saving_someone_elses_row_is_told_why() {
    let svc = service().await;
    let app = app(&svc);
    let row = svc
        .create(
            &person(1),
            ListingInput {
                offer_type: "أرض".into(),
                ..Default::default()
            },
            Source::Web,
        )
        .await
        .unwrap();
    let uri = format!("/listings/{}", row.id);
    let (st, page) = post(&app, 2, &uri, &[("offer_type", "مسروق")]).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert!(page.contains("لا يمكنك تعديل"));
    assert_eq!(svc.get(1, row.id).await.unwrap().unwrap().offer_type, "أرض");
}

#[tokio::test]
async fn broken_links_get_arabic_pages_not_parser_errors() {
    let svc = service().await;
    let app = app(&svc);
    for uri in [
        "/listings/abc",
        "/listings/99999999999999999999",
        "/listings/-1",
    ] {
        let (st, page) = get(&app, uri).await;
        assert_eq!(st, StatusCode::NOT_FOUND, "{uri}");
        assert!(
            page.contains("dir=\"rtl\"") && !page.contains("Cannot parse"),
            "{uri}: {page}"
        );
    }
    for uri in [
        "/rows?offset=abc",
        "/rows?offset=-5",
        "/?status=zzz&offset=1e9",
        "/export.csv?offset=x",
    ] {
        let (st, page) = get(&app, uri).await;
        assert_eq!(st, StatusCode::OK, "{uri}: {page}");
        assert!(!page.contains("deserialize"), "{uri}");
    }
}

#[tokio::test]
async fn an_old_form_filled_in_with_a_different_property_is_a_new_row() {
    let svc = service().await;
    let by = person(1);
    let key = "k-abcdefghijklmnop";
    let first = svc
        .create_once(
            &by,
            ListingInput {
                offer_type: "فيلا".into(),
                ..Default::default()
            },
            Source::Web,
            key,
        )
        .await
        .unwrap();
    let other = svc
        .create_once(
            &by,
            ListingInput {
                offer_type: "شقة".into(),
                ..Default::default()
            },
            Source::Web,
            key,
        )
        .await
        .unwrap();
    assert_ne!(
        first.id, other.id,
        "a different property must never be swallowed"
    );
    assert_eq!(count(&svc).await, 2);
}
