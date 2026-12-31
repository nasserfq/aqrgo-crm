#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test: a failed step should fail the test"
)]

//! End-to-end through HTTP: sign in with an emailed code, add a row, see it,
//! and confirm another user can't.

use std::sync::{Arc, Mutex};

use axum::{
    body::Body,
    http::{header, Request, StatusCode},
    Router,
};
use http_body_util::BodyExt;
use tower::ServiceExt;

#[derive(Default, Clone)]
struct Inbox(Arc<Mutex<Option<String>>>);

#[async_trait::async_trait]
impl auth::CodeMailer for Inbox {
    async fn send_login_code(&self, _email: &str, code: &str) -> Result<(), String> {
        *self.0.lock().unwrap() = Some(code.to_string());
        Ok(())
    }
}

async fn app() -> (Router, Inbox) {
    app_with_ai(None).await
}

async fn app_with_ai(extractor: Option<Arc<dyn ai::LeadExtractor>>) -> (Router, Inbox) {
    let pool = testkit::fresh_pool().await;
    app::migrate(&pool).await.unwrap();
    let inbox = Inbox::default();
    let web = auth::web::WebConfig {
        public_url: "http://localhost".into(),
        google: None,
        telegram_bot: Some("aqrgo_bot".into()),
        whatsapp_number: Some("966500000000".into()),
        apple_web_client_id: None,
    };
    let modules = app::Modules::new(
        pool.clone(),
        jobs::Jobs::new(pool),
        Arc::new(inbox.clone()),
        auth::AuthConfig::default(),
        web,
        Some("s".repeat(20)),
        Some(whatsapp::webhook::HookConfig {
            app_secret: "app-secret".into(),
            verify_token: "verify-me".into(),
        }),
    );
    let mut modules = modules;
    modules.extractor = extractor;
    (app::router(&modules), inbox)
}

async fn call(
    app: &Router,
    req: Request<Body>,
) -> (StatusCode, Option<String>, Option<String>, String) {
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let cookie = res
        .headers()
        .get(header::SET_COOKIE)
        .map(|v| v.to_str().unwrap().split(';').next().unwrap().to_string());
    let location = res
        .headers()
        .get(header::LOCATION)
        .map(|v| v.to_str().unwrap().to_string());
    let body =
        String::from_utf8(res.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    (status, cookie, location, body)
}

/// Like [`call`], with the response headers.
async fn call_full(
    app: &Router,
    req: Request<Body>,
) -> (StatusCode, axum::http::HeaderMap, (), String) {
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let body =
        String::from_utf8(res.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    (status, headers, (), body)
}

fn form(uri: &str, body: &str, cookie: Option<&str>) -> Request<Body> {
    let mut b =
        Request::post(uri).header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
    if let Some(c) = cookie {
        b = b.header(header::COOKIE, c);
    }
    b.body(Body::from(body.to_string())).unwrap()
}

fn get(uri: &str, cookie: Option<&str>) -> Request<Body> {
    let mut b = Request::get(uri);
    if let Some(c) = cookie {
        b = b.header(header::COOKIE, c);
    }
    b.body(Body::empty()).unwrap()
}

fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

async fn sign_in(app: &Router, inbox: &Inbox, email: &str) -> String {
    let (status, _, _, body) = call(
        app,
        form("/login/email", &format!("email={}", enc(email)), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("رمز الدخول"), "code step shown");
    let code = inbox.0.lock().unwrap().clone().unwrap();
    let (status, cookie, location, _) = call(
        app,
        form(
            "/login/verify",
            &format!("email={}&code={code}", enc(email)),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(location.as_deref(), Some("/"));
    cookie.expect("session cookie")
}

#[tokio::test]
async fn sign_in_add_a_row_and_see_it_in_the_table() {
    let (app, inbox) = app().await;

    // Not signed in: private pages send you to the login page.
    let (status, _, location, _) = call(&app, get("/listings/new", None)).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(location.as_deref(), Some("/login"));

    let me = sign_in(&app, &inbox, "nasser@example.com").await;

    let (_, _, _, page) = call(&app, get("/", Some(&me))).await;
    assert!(
        page.contains("بيانات الوسيط") && page.contains("اليوم والتاريخ"),
        "all columns present"
    );
    assert!(page.contains("dir=\"rtl\""));

    let row = format!(
        "offer_type={}&plan_no=2456&plot_no=12&area=625&frontages=&location={}&price={}&buyer=&seller=&broker=&rooms=44&details={}&listed_on=2026-11-13&status=available",
        enc("أرض للبيع"), enc("حي الملقا"), enc("على السوم"), enc("مصعد راكب")
    );
    let (status, _, location, _) = call(&app, form("/listings/new", &row, Some(&me))).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(location.as_deref(), Some("/"));

    let (_, _, _, page) = call(&app, get("/", Some(&me))).await;
    assert!(page.contains("حي الملقا"));
    assert!(page.contains("الجمعة"), "weekday shown for 13 Nov 2026");
    assert!(page.contains("١"), "row number in Arabic digits");
    assert!(
        page.contains("عدد الغرف") && page.contains("مصعد راكب"),
        "extra details shown"
    );
    assert!(
        page.contains(r#"<b data-count="1">1</b><span class="kbar"><i class="available" style="--w:100%"></i>"#),
        "the available counter shows the one row: {page}"
    );
    assert!(
        page.contains(r#"name="status" value="reserved""#),
        "status filter offers each status"
    );

    let (_, _, _, csv) = call(&app, get("/export.csv", Some(&me))).await;
    assert!(csv.contains("حي الملقا"));

    // Someone else signs in and sees an empty table.
    let other = sign_in(&app, &inbox, "other@example.com").await;
    let (_, _, _, page) = call(&app, get("/", Some(&other))).await;
    assert!(!page.contains("حي الملقا"));
}

#[tokio::test]
async fn telegram_webhook_rejects_wrong_secret() {
    let (app, _) = app().await;
    let req = Request::post("/telegram/webhook")
        .header("x-telegram-bot-api-secret-token", "wrong")
        .body(Body::from("{}"))
        .unwrap();
    let (status, _, _, _) = call(&app, req).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let req = Request::post("/telegram/webhook")
        .header("x-telegram-bot-api-secret-token", "s".repeat(20))
        .body(Body::from(r#"{"update_id":1}"#))
        .unwrap();
    let (status, _, _, _) = call(&app, req).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn telegram_webhook_deduplicates_retried_updates() {
    let pool = testkit::fresh_pool().await;
    app::migrate(&pool).await.unwrap();
    let hook =
        telegram::webhook::router(jobs::Jobs::new(pool.clone()), pool.clone(), "secret".into());
    for _ in 0..2 {
        let req = Request::post("/telegram/webhook")
            .header("x-telegram-bot-api-secret-token", "secret")
            .body(Body::from(r#"{"update_id":42}"#))
            .unwrap();
        let (status, _, _, _) = call(&hook, req).await;
        assert_eq!(status, StatusCode::OK);
    }
    let queued: i64 =
        sqlx::query_scalar("SELECT count(*) FROM jobs.jobs WHERE kind = 'telegram_update'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(queued, 1, "retried update_id is queued only once");
}

#[tokio::test]
async fn telegram_webhook_accepts_an_update_with_a_nul_character() {
    // Postgres JSONB can't store \u0000. Before, such an update got 503 on
    // every redelivery, so Telegram kept resending it.
    let pool = testkit::fresh_pool().await;
    app::migrate(&pool).await.unwrap();
    let hook =
        telegram::webhook::router(jobs::Jobs::new(pool.clone()), pool.clone(), "secret".into());
    let req = Request::post("/telegram/webhook")
        .header("x-telegram-bot-api-secret-token", "secret")
        .body(Body::from(
            r#"{"update_id":7,"message":{"text":"\u0000 أرض للبيع"}}"#,
        ))
        .unwrap();
    let (status, _, _, _) = call(&hook, req).await;
    assert_eq!(status, StatusCode::OK);
    let text: String = sqlx::query_scalar(
        "SELECT payload->'message'->>'text' FROM jobs.jobs WHERE kind = 'telegram_update'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(text, " أرض للبيع");
}

#[tokio::test]
async fn account_page_offers_a_whatsapp_link_that_prefills_the_link_message() {
    let (app, inbox) = app().await;
    let me = sign_in(&app, &inbox, "nasser@example.com").await;
    let (_, _, _, page) = call(&app, get("/account", Some(&me))).await;
    assert!(page.contains("ربط واتساب"), "{page}");
    let (_, _, _, page) = call(&app, form("/account/whatsapp", "", Some(&me))).await;
    // "ربط حسابي في AQRGO: " percent-encoded, then the one-time code.
    assert!(
        page.contains("https://wa.me/966500000000?text=%D8%B1%D8%A8%D8%B7%20%D8%AD%D8%B3%D8%A7%D8%A8%D9%8A%20%D9%81%D9%8A%20AQRGO%3A%20"),
        "{page}"
    );
}

#[tokio::test]
async fn whatsapp_webhook_is_mounted_and_checks_the_verify_token() {
    let (app, _) = app().await;
    let path = "/whatsapp/webhook?hub.mode=subscribe&hub.challenge=7&hub.verify_token=";
    let (status, _, _, body) = call(&app, get(&format!("{path}verify-me"), None)).await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, "7"));
    let (status, _, _, _) = call(&app, get(&format!("{path}nope"), None)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn account_page_offers_telegram_link() {
    let (app, inbox) = app().await;
    let me = sign_in(&app, &inbox, "nasser@example.com").await;
    let (_, _, _, page) = call(&app, form("/account/telegram", "", Some(&me))).await;
    assert!(page.contains("https://t.me/aqrgo_bot?start="), "{page}");
}

#[tokio::test]
async fn signed_out_visitors_see_the_landing_page() {
    let (app, _) = app().await;
    let (status, _, _, page) = call(&app, get("/", None)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains(r#"href="/login""#), "a way in");
    assert!(page.contains("تيليجرام"), "explains the Telegram flow");
    assert!(!page.contains("بيانات الوسيط"), "no private table");
    assert!(!page.contains("—"), "no em-dashes");
}

#[tokio::test]
async fn stylesheet_url_changes_with_its_content_so_phones_never_keep_old_styles() {
    let (app, _) = app().await;
    let (_, _, _, page) = call(&app, get("/", None)).await;
    let v = common::ui::CSS_VERSION;
    assert!(
        page.contains(&format!("/static/app.css?v={v}")),
        "versioned stylesheet link"
    );
}

#[tokio::test]
async fn htmx_is_served_from_our_own_domain_so_live_search_never_depends_on_a_cdn() {
    let (app, _) = app().await;
    let (_, _, _, page) = call(&app, get("/", None)).await;
    assert!(
        page.contains(r#"src="/static/htmx-2.0.4.js""#),
        "self-hosted htmx"
    );
    assert!(!page.contains("unpkg.com"), "no third-party script host");
    let (status, _, _, js) = call(&app, get("/static/htmx-2.0.4.js", None)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(js.contains("htmx"), "serves the library");
}

#[tokio::test]
async fn pages_load_front_end_error_reporting_which_stays_empty_while_sentry_is_off() {
    let (app, _) = app().await;
    let (_, _, _, page) = call(&app, get("/", None)).await;
    assert!(
        page.contains(r#"src="/telemetry.js""#),
        "every page loads it"
    );
    let (status, _, _, js) = call(&app, get("/telemetry.js", None)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        js.is_empty(),
        "no DSN in tests, so nothing is sent anywhere"
    );
}

fn on_host(host: &str, uri: &str) -> Request<Body> {
    Request::get(uri)
        .header(header::HOST, host)
        .body(Body::empty())
        .unwrap()
}

async fn agent_with_a_site(app: &Router, inbox: &Inbox) -> String {
    let me = sign_in(app, inbox, "nasser@example.com").await;
    let row = format!(
        "offer_type={}&location={}&price=1500000&rooms=5&seller={}&buyer={}&details={}&status=available",
        enc("فيلا للبيع"),
        enc("حي الملقا"),
        enc("أبو فهد 0500000001"),
        enc("سالم 0500000002"),
        enc("المالك مستعجل")
    );
    call(app, form("/listings/new", &row, Some(&me))).await;
    let site = format!(
        "slug=alnukhba&published=on&company_name={}&tagline={}&services={}&license_no=1200012345&whatsapp=0551234567&phone=0551234567&accent=%230f766e",
        enc("مكتب النخبة العقاري"),
        enc("نبيع ونؤجر في شمال الرياض"),
        enc("تسويق العقارات\nإدارة الأملاك")
    );
    let (status, _, location, body) = call(app, form("/site", &site, Some(&me))).await;
    assert_eq!(status, StatusCode::SEE_OTHER, "{body}");
    assert_eq!(location.as_deref(), Some("/site?saved=1"));
    me
}

#[tokio::test]
async fn an_agent_publishes_a_site_that_anyone_can_open() {
    let (app, inbox) = app().await;
    let me = agent_with_a_site(&app, &inbox).await;

    let (status, _, _, page) = call(&app, get("/site?saved=1", Some(&me))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("مكتب النخبة العقاري") && page.contains("alnukhba"));
    assert!(page.contains("حي الملقا"), "listings to show or hide");
    assert!(
        page.contains(r#"href="http://alnukhba.localhost""#),
        "the site's own address"
    );
    assert!(!page.contains("/s/alnukhba"), "no path address");

    {
        let (status, _, _, site) = call(&app, on_host("alnukhba.localhost", "/")).await;
        assert_eq!(status, StatusCode::OK);
        assert!(site.contains("dir=\"rtl\""));
        assert!(site.contains("مكتب النخبة العقاري") && site.contains("إدارة الأملاك"));
        assert!(site.contains("1200012345"), "Fal licence shown");
        assert!(site.contains("https://wa.me/966551234567"));
        assert!(site.contains("tel:+966551234567"));
        assert!(site.contains("حي الملقا") && site.contains("فيلا للبيع"));
        assert!(site.contains("#0f766e"), "owner's colour");
        for private in ["0500000001", "0500000002", "مستعجل"] {
            assert!(!site.contains(private), "leaked {private}");
        }
    }
}

#[tokio::test]
async fn unknown_or_unpublished_sites_are_not_found() {
    let (app, inbox) = app().await;
    let me = agent_with_a_site(&app, &inbox).await;
    let (status, _, _, _) = call(&app, on_host("nobody.localhost", "/")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let off = format!("slug=alnukhba&company_name={}", enc("مكتب النخبة العقاري"));
    call(&app, form("/site", &off, Some(&me))).await;
    let (status, _, _, _) = call(&app, on_host("alnukhba.localhost", "/")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn old_path_links_move_to_the_sites_own_address() {
    let (app, inbox) = app().await;
    agent_with_a_site(&app, &inbox).await;
    let (status, _, location, _) = call(&app, get("/s/alnukhba", None)).await;
    assert_eq!(status, StatusCode::PERMANENT_REDIRECT);
    assert_eq!(location.as_deref(), Some("http://alnukhba.localhost/"));
    let (status, _, _, _) = call(&app, get("/s/nobody", None)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_site_address_never_opens_the_crm() {
    let (app, inbox) = app().await;
    agent_with_a_site(&app, &inbox).await;
    for path in ["/listings/new", "/account", "/login", "/export.csv"] {
        let (status, _, _, _) = call(&app, on_host("alnukhba.localhost", path)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }
    // Unknown or multi-level hosts arriving via the catch-all proxy never reach the CRM.
    for host in ["evil.com", "admin.localhost", "a.b.localhost"] {
        for path in ["/", "/login"] {
            let (status, _, _, _) = call(&app, on_host(host, path)).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{host}{path}");
        }
        // Internal container health checks still pass on any host.
        let (status, _, _, _) = call(&app, on_host(host, "/healthz")).await;
        assert_eq!(status, StatusCode::OK, "{host}/healthz");
    }
    // The main address is untouched.
    let (status, _, _, _) = call(&app, on_host("localhost", "/login")).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn certificates_are_only_approved_for_published_sites() {
    let (app, inbox) = app().await;
    agent_with_a_site(&app, &inbox).await;
    let (status, _, _, _) = call(&app, get("/sites/tls-check?host=alnukhba.localhost", None)).await;
    assert_eq!(status, StatusCode::OK);
    for host in ["nobody.localhost", "evil.com", "localhost"] {
        let (status, _, _, _) =
            call(&app, get(&format!("/sites/tls-check?host={host}"), None)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{host}");
    }
}

#[tokio::test]
async fn a_site_without_a_logo_answers_the_browsers_icon_request_quietly() {
    // Browsers ask every site for /favicon.ico; a 404 there shows up as an
    // error in every visitor's console.
    let (app, inbox) = app().await;
    agent_with_a_site(&app, &inbox).await;
    let (status, _, _, _) = call(&app, on_host("alnukhba.localhost", "/favicon.ico")).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn an_agent_uploads_a_logo_for_their_site() {
    let (app, inbox) = app().await;
    let me = agent_with_a_site(&app, &inbox).await;
    let png: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3];
    let mut body = b"--XyZ\r\nContent-Disposition: form-data; name=\"logo\"; filename=\"l.png\"\r\nContent-Type: image/png\r\n\r\n".to_vec();
    body.extend_from_slice(png);
    body.extend_from_slice(b"\r\n--XyZ--\r\n");
    let req = Request::post("/site/logo")
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=XyZ")
        .header(header::COOKIE, &me)
        .body(Body::from(body))
        .unwrap();
    let (status, _, location, _) = call(&app, req).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(location.as_deref(), Some("/site?saved=1"));

    {
        let res = app
            .clone()
            .oneshot(on_host("alnukhba.localhost", "/logo"))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()[header::CONTENT_TYPE], "image/png");
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(&bytes[..], png);
    }
    let icon = app
        .clone()
        .oneshot(on_host("alnukhba.localhost", "/favicon.ico"))
        .await
        .unwrap();
    assert_eq!(icon.status(), StatusCode::OK, "the logo is the site's icon");
    let (_, _, _, site) = call(&app, on_host("alnukhba.localhost", "/")).await;
    assert!(site.contains("src=\"/logo"));
    let res = app
        .clone()
        .oneshot(get("/site/logo", Some(&me)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK, "owner preview");
    assert_eq!(res.headers()[header::CACHE_CONTROL], "private, no-store");
}

#[tokio::test]
async fn a_logo_that_is_too_big_says_so() {
    let (app, inbox) = app().await;
    let me = agent_with_a_site(&app, &inbox).await;
    let mut body = b"--XyZ\r\nContent-Disposition: form-data; name=\"logo\"; filename=\"l.png\"\r\nContent-Type: image/png\r\n\r\n".to_vec();
    body.extend_from_slice(&vec![0u8; 700 * 1024]);
    body.extend_from_slice(b"\r\n--XyZ--\r\n");
    let req = Request::post("/site/logo")
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=XyZ")
        .header(header::COOKIE, &me)
        .body(Body::from(body))
        .unwrap();
    let (status, _, _, page) = call(&app, req).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(page.contains("أكبر من"), "{page}");
}

#[tokio::test]
async fn a_mistyped_address_shows_an_arabic_page_not_found() {
    let (app, inbox) = app().await;
    let me = sign_in(&app, &inbox, "lost@example.com").await;
    for cookie in [None, Some(me.as_str())] {
        for path in ["/nope", "/listings/9/oops", "/static/nope.css"] {
            let (status, _, _, html) = call(&app, get(path, cookie)).await;
            assert_eq!(
                status,
                StatusCode::NOT_FOUND,
                "{path} signed in: {}",
                cookie.is_some()
            );
            assert!(html.contains("الصفحة غير موجودة"), "{path}: {html}");
            assert!(html.contains("href=\"/\""), "{path} links home");
        }
    }
    // The apps' JSON API still asks for a token on its own routes.
    let (status, _, _, _) = call(&app, get("/api/v1/listings", None)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_terms_of_use_are_public_and_linked_from_the_privacy_policy() {
    let (app, _) = app().await;
    let (status, _, _, html) = call(&app, get("/terms", None)).await;
    assert_eq!(status, StatusCode::OK);
    for part in [
        "شروط الاستخدام",
        "الاسترجاع والاستبدال",
        "رخصة الإعلان العقاري",
        "nafa050@gmail.com",
    ] {
        assert!(html.contains(part), "the terms cover {part}");
    }
    let (_, _, _, privacy) = call(&app, get("/privacy", None)).await;
    assert!(privacy.contains("href=\"/terms\""));
}

#[tokio::test]
async fn the_privacy_policy_is_public() {
    let (app, _) = app().await;
    let (status, _, _, html) = call(&app, get("/privacy", None)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("سياسة الخصوصية"));
    assert!(html.contains("nafa050@gmail.com"));
    assert!(html.contains("حذف الحساب"));
    assert!(
        html.contains("متوافق مع نظام حماية البيانات الشخصية (PDPL)"),
        "the policy states PDPL compliance"
    );
    for right in [
        "تنزيل بياناتي",
        "التصحيح",
        "سحب الموافقة",
        "خارج المملكة",
        "كم نحتفظ بها",
        "ملفات تعريف الارتباط",
        "إتلاف البيانات",
        "النسخ الاحتياطية",
    ] {
        assert!(html.contains(right), "the policy covers {right}");
    }
    // Nasser's choice (2026-12-19): the policy doesn't invite complaints to SDAIA.
    assert!(!html.contains("الشكوى"));
    let (_, _, _, landing) = call(&app, get("/", None)).await;
    assert!(
        landing.contains("href=\"/privacy#pdpl\""),
        "the landing footer links the PDPL statement"
    );
}

async fn add_row(app: &Router, me: &str, location: &str) {
    let row = format!(
        "offer_type={}&plan_no=1&plot_no=2&area=500&frontages=&location={}&price=&buyer={}&seller=&broker=&details=&listed_on=2026-12-19&status=available",
        enc("أرض للبيع"), enc(location), enc("أبو فهد 0500000000")
    );
    let (status, _, _, _) = call(app, form("/listings/new", &row, Some(me))).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn a_person_downloads_everything_kept_about_them_and_corrects_their_name() {
    let (app, inbox) = app().await;
    let me = sign_in(&app, &inbox, "nasser@example.com").await;
    add_row(&app, &me, "حي النرجس").await;

    let (_, _, _, account) = call(&app, get("/account", Some(&me))).await;
    assert!(account.contains("href=\"/account/export.json\""));
    assert!(account.contains("action=\"/account/delete\""));

    let (status, _, location, _) = call(
        &app,
        form("/account/name", &format!("name={}", enc("ناصر")), Some(&me)),
    )
    .await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(location.as_deref(), Some("/account"));

    let res = app
        .clone()
        .oneshot(get("/account/export.json", Some(&me)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert!(res
        .headers()
        .get(header::CONTENT_DISPOSITION)
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("attachment"));
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let export: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(export["account"]["email"], "nasser@example.com");
    assert_eq!(export["account"]["name"], "ناصر");
    assert_eq!(export["listings"][0]["location"], "حي النرجس");
    assert_eq!(export["listings"][0]["buyer"], "أبو فهد 0500000000");
    assert!(export["offices"].as_array().is_some_and(|o| !o.is_empty()));
    let raw = String::from_utf8(body.to_vec()).unwrap();
    let token = me.split('=').nth(1).unwrap();
    assert!(!raw.contains(token), "the session token is not exported");

    // Someone else's export holds none of it.
    let other = sign_in(&app, &inbox, "other@example.com").await;
    let (_, _, _, theirs) = call(&app, get("/account/export.json", Some(&other))).await;
    assert!(!theirs.contains("حي النرجس") && !theirs.contains("nasser@example.com"));
}

#[tokio::test]
async fn a_person_deletes_their_account_from_the_website() {
    let (app, inbox) = app().await;
    let me = sign_in(&app, &inbox, "nasser@example.com").await;
    add_row(&app, &me, "حي العارض").await;

    let (status, cookie, location, _) = call(&app, form("/account/delete", "", Some(&me))).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(location.as_deref(), Some("/?deleted=1"));
    assert!(cookie.is_some(), "the session cookie is cleared");

    // The old session no longer opens anything.
    let (status, _, location, _) = call(&app, get("/account", Some(&me))).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(location.as_deref(), Some("/login"));

    // The front page it lands on says the account is gone.
    let (_, _, _, landing) = call(&app, get("/?deleted=1", None)).await;
    assert!(landing.contains("انحذف حسابك وكل بياناته نهائياً."));
    let (_, _, _, plain) = call(&app, get("/", None)).await;
    assert!(!plain.contains("انحذف حسابك"));

    // Signing up again with the same email starts empty.
    let again = sign_in(&app, &inbox, "nasser@example.com").await;
    let (_, _, _, page) = call(&app, get("/", Some(&again))).await;
    assert!(!page.contains("حي العارض"));
}

/// Tables that hold a person's account and rows, in restore order.
const BACKED_UP: [&str; 5] = [
    "auth.users",
    "teams.offices",
    "teams.memberships",
    "teams.current_office",
    "listings.listings",
];

async fn count(pool: &sqlx::PgPool, table: &str) -> i64 {
    sqlx::query_scalar(&format!("SELECT count(*) FROM {table}"))
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_deleted_account_stays_deleted_when_an_older_backup_is_restored() {
    let pool = testkit::fresh_pool().await;
    app::migrate(&pool).await.unwrap();
    let db: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    let log = std::env::temp_dir().join(format!("aqrgo-erasures-{db}.log"));
    let inbox = Inbox::default();
    let mut modules = app::Modules::new(
        pool.clone(),
        jobs::Jobs::new(pool.clone()),
        Arc::new(inbox.clone()),
        auth::AuthConfig::default(),
        auth::web::WebConfig {
            public_url: "http://localhost".into(),
            google: None,
            telegram_bot: None,
            whatsapp_number: None,
            apple_web_client_id: None,
        },
        None,
        None,
    );
    modules.erasure_log = Some(log.clone());
    let app = app::router(&modules);
    let me = sign_in(&app, &inbox, "nasser@example.com").await;
    add_row(&app, &me, "حي الياسمين").await;

    // Last night's backup holds the account and its row.
    for (i, table) in BACKED_UP.iter().enumerate() {
        sqlx::query(&format!(
            "CREATE TABLE public.snap{i} AS SELECT * FROM {table}"
        ))
        .execute(&pool)
        .await
        .unwrap();
    }

    let (status, ..) = call(&app, form("/account/delete", "", Some(&me))).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(count(&pool, "auth.users").await, 0);

    // The server is restored from that backup, so the account is back.
    let restore = |pool: sqlx::PgPool| async move {
        for (i, table) in BACKED_UP.iter().enumerate() {
            sqlx::query(&format!("INSERT INTO {table} SELECT * FROM public.snap{i}"))
                .execute(&pool)
                .await
                .unwrap();
        }
    };
    restore(pool.clone()).await;
    assert_eq!(count(&pool, "auth.users").await, 1);
    assert_eq!(count(&pool, "listings.listings").await, 1);

    // On start the app replays the deletions kept outside the database.
    assert_eq!(modules.replay_erasures(&log).await.unwrap(), 1);
    assert_eq!(count(&pool, "auth.users").await, 0);
    assert_eq!(count(&pool, "listings.listings").await, 0);
    assert_eq!(count(&pool, "teams.memberships").await, 0);

    // A restored sequence can hand the same id to a new person; their
    // account was made at another time, so the replay leaves it alone.
    sqlx::query("UPDATE public.snap0 SET created_at = now() + interval '1 day'")
        .execute(&pool)
        .await
        .unwrap();
    restore(pool.clone()).await;
    assert_eq!(modules.replay_erasures(&log).await.unwrap(), 0);
    assert_eq!(count(&pool, "auth.users").await, 1);

    // The log keeps ids and times only, never an email or a name.
    let kept = std::fs::read_to_string(&log).unwrap();
    assert!(!kept.contains("nasser"), "no email in the erasure log");
    std::fs::remove_file(&log).unwrap();
}

#[tokio::test]
async fn visitors_can_open_a_made_up_sample_site_before_signing_up() {
    let (app, _) = app().await;
    let (status, _, _, page) = call(&app, get("/sample-site", None)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("هذا موقع تجريبي"));
    assert!(page.contains("حي الملقا"));
    assert!(page.contains(r#"<meta name="robots" content="noindex">"#));
    // Made up through and through: nobody real can be called or messaged.
    assert!(!page.contains("wa.me") && !page.contains("tel:"));
}

fn with_header(mut req: Request<Body>, name: &'static str, value: &str) -> Request<Body> {
    req.headers_mut().insert(name, value.parse().unwrap());
    req
}

#[tokio::test]
async fn a_hostile_page_cannot_post_the_login_form_for_you() {
    let (app, inbox) = app().await;
    let (status, ..) = call(
        &app,
        form("/login/email", "email=attacker%40example.com", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let code = inbox.0.lock().unwrap().clone().unwrap();
    let body = format!("email=attacker%40example.com&code={code}");

    // Modern browsers say where a form post came from.
    let req = with_header(
        form("/login/verify", &body, None),
        "sec-fetch-site",
        "cross-site",
    );
    let (status, cookie, ..) = call(&app, req).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(cookie.is_none(), "no session cookie for a cross-site post");

    // Older ones only send Origin.
    let req = with_header(
        with_header(form("/login/verify", &body, None), "host", "localhost"),
        "origin",
        "https://evil.example",
    );
    assert_eq!(call(&app, req).await.0, StatusCode::FORBIDDEN);

    // The real login page posting to itself still works.
    let req = with_header(
        with_header(
            with_header(form("/login/verify", &body, None), "host", "localhost"),
            "origin",
            "http://localhost",
        ),
        "sec-fetch-site",
        "same-origin",
    );
    let (status, cookie, ..) = call(&app, req).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert!(cookie.is_some());
}

#[tokio::test]
async fn signed_in_forms_and_logout_refuse_cross_site_posts() {
    let (app, inbox) = app().await;
    let session = sign_in(&app, &inbox, "agent@example.com").await;

    for uri in ["/auth/logout", "/account/telegram", "/site"] {
        let req = with_header(
            form(uri, "", Some(&session)),
            "sec-fetch-site",
            "cross-site",
        );
        assert_eq!(call(&app, req).await.0, StatusCode::FORBIDDEN, "{uri}");
    }
    // Still signed in.
    let (status, ..) = call(&app, get("/account", Some(&session))).await;
    assert_eq!(status, StatusCode::OK);

    // Authenticated pages carry baseline security headers and are never cached.
    let res = app
        .clone()
        .oneshot(get("/account", Some(&session)))
        .await
        .unwrap();
    assert_eq!(res.headers()[header::X_FRAME_OPTIONS], "DENY");
    assert_eq!(res.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(
        res.headers()[header::REFERRER_POLICY],
        "strict-origin-when-cross-origin"
    );
    assert_eq!(res.headers()[header::CACHE_CONTROL], "private, no-store");

    // Telegram's webhook is a server-to-server post and is not affected.
    let req = with_header(
        Request::post("/telegram/webhook")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{}"))
            .unwrap(),
        "origin",
        "https://evil.example",
    );
    assert_ne!(call(&app, req).await.0, StatusCode::FORBIDDEN);
}

/// Rows drawn in a table page (each opens its listing on click).
fn table_rows(page: &str) -> usize {
    page.matches("<tr onclick=").count()
}

#[tokio::test]
async fn the_table_shows_the_newest_rows_and_loads_more_on_demand() {
    let (app, inbox) = app().await;
    let me = sign_in(&app, &inbox, "nasser@example.com").await;
    let extra = 5;
    let n = listings::PAGE_SIZE + extra;
    for i in 1..=n {
        let row = format!(
            "offer_type={}&location={}&listed_on=2026-11-13&status=available",
            enc("أرض للبيع"),
            enc(&format!("حي رقم {i}"))
        );
        let (status, _, _, _) = call(&app, form("/listings/new", &row, Some(&me))).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
    }

    // The first page draws one page of rows, newest first, and offers the rest.
    let (_, _, _, page) = call(&app, get("/", Some(&me))).await;
    assert_eq!(
        table_rows(&page),
        usize::try_from(listings::PAGE_SIZE).unwrap()
    );
    assert!(page.contains(&format!("حي رقم {n}<")), "newest row shown");
    assert!(
        !page.contains("حي رقم 1<"),
        "oldest row waits for load more"
    );
    assert!(
        page.contains(&format!(r#"data-total="{n}""#)),
        "the counter still knows how many rows match"
    );
    let more = format!(r#"hx-get="/rows?offset={}""#, listings::PAGE_SIZE);
    assert!(page.contains(&more), "a load-more row: {page}");

    // Loading more appends the rest, with no empty-table message and no further link.
    let (status, _, _, rest) = call(
        &app,
        get(&format!("/rows?offset={}", listings::PAGE_SIZE), Some(&me)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(table_rows(&rest), usize::try_from(extra).unwrap());
    assert!(rest.contains("حي رقم 1<"));
    assert!(!rest.contains("offset="), "nothing left to load");
    assert!(!rest.contains("class=\"empty\""));

    // A search keeps its words in the load-more link.
    let (_, _, _, found) = call(&app, get(&format!("/rows?q={}", enc("حي رقم")), Some(&me))).await;
    assert_eq!(
        table_rows(&found),
        usize::try_from(listings::PAGE_SIZE).unwrap()
    );
    assert!(
        found.contains(&format!(
            "/rows?q={}&#38;offset={}",
            "%D8%AD%D9%8A+%D8%B1%D9%82%D9%85",
            listings::PAGE_SIZE
        )),
        "search kept: {found}"
    );

    // Past the end there is nothing more to draw.
    let (_, _, _, past) = call(&app, get("/rows?offset=1000", Some(&me))).await;
    assert_eq!(table_rows(&past), 0);
    assert!(!past.contains("class=\"empty\""));
}

#[tokio::test]
async fn responses_are_compressed_for_browsers_that_ask() {
    let (app, _) = app().await;
    for (encoding, uri) in [
        ("gzip", "/static/app.css"),
        ("br", "/static/app.css"),
        ("gzip", "/"),
        ("br", "/static/htmx-2.0.4.js"),
    ] {
        let req = with_header(get(uri, None), "accept-encoding", encoding);
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers()
                .get(header::CONTENT_ENCODING)
                .map(|v| v.to_str().unwrap()),
            Some(encoding),
            "{uri} over {encoding}"
        );
    }
    // Clients that don't ask get plain bytes.
    let res = app
        .clone()
        .oneshot(get("/static/app.css", None))
        .await
        .unwrap();
    assert!(res.headers().get(header::CONTENT_ENCODING).is_none());
}

fn cookies(res: &axum::response::Response) -> Vec<String> {
    res.headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn the_landing_try_box_lands_in_the_paste_box_after_sign_in() {
    let (app, inbox) = app().await;
    let lead = "أرض للبيع بالملقا 625م";
    let wanted = format!("/listings/new?paste={}", enc(lead));

    // Signed out: off to sign in, remembering where the person was going.
    let res = app.clone().oneshot(get(&wanted, None)).await.unwrap();
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    let next = cookies(&res)
        .into_iter()
        .find(|c| c.starts_with("aqrgo_next="))
        .expect("return path remembered");
    assert!(next.contains("HttpOnly"), "{next}");
    let next = next.split(';').next().unwrap().to_string();

    // Sign in with an emailed code, carrying the browser's cookie.
    call(&app, form("/login/email", "email=try%40example.com", None)).await;
    let code = inbox.0.lock().unwrap().clone().unwrap();
    let res = app
        .clone()
        .oneshot(form(
            "/login/verify",
            &format!("email=try%40example.com&code={code}"),
            Some(&next),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        res.headers()
            .get(header::LOCATION)
            .unwrap()
            .to_str()
            .unwrap(),
        wanted
    );
    let set = cookies(&res);
    assert!(
        set.iter().any(|c| c.starts_with("aqrgo_next=;")
            || c.starts_with("aqrgo_next=") && c.contains("Max-Age=0")),
        "return path forgotten: {set:?}"
    );
    let me = set
        .iter()
        .find(|c| c.starts_with("aqrgo_session="))
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    let (status, _, _, page) = call(&app, get(&wanted, Some(&me))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        page.contains("action=\"/listings/read\""),
        "paste box shown"
    );
    assert!(page.contains(lead), "pasted text waits in the box");
}

#[tokio::test]
async fn sign_in_never_returns_to_another_site() {
    let (app, inbox) = app().await;
    for evil in [
        "aqrgo_next=//evil.example/x",
        "aqrgo_next=https://evil.example",
    ] {
        call(&app, form("/login/email", "email=safe%40example.com", None)).await;
        let code = inbox.0.lock().unwrap().clone().unwrap();
        let (status, _, location, _) = call(
            &app,
            form(
                "/login/verify",
                &format!("email=safe%40example.com&code={code}"),
                Some(evil),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(location.as_deref(), Some("/"), "{evil}");
    }
}

struct FakeReader;

#[async_trait::async_trait]
impl ai::LeadExtractor for FakeReader {
    async fn extract(
        &self,
        text: &str,
        _today: chrono::NaiveDate,
    ) -> Result<Vec<listings::ListingInput>, String> {
        let row = |location: &str| listings::ListingInput {
            offer_type: "أرض للبيع".into(),
            location: location.into(),
            plan_no: "2456".into(),
            ..Default::default()
        };
        Ok(match text {
            t if t.contains("عرضين") => vec![row("حي الملقا"), row("حي النرجس")],
            t if t.contains("للبيع") => vec![row("حي الملقا")],
            _ => vec![],
        })
    }
}

#[tokio::test]
async fn the_web_paste_box_fills_the_new_row_form() {
    let (app, inbox) = app_with_ai(Some(Arc::new(FakeReader))).await;
    let me = sign_in(&app, &inbox, "paste@example.com").await;

    let (status, _, _, page) = call(&app, get("/listings/new", Some(&me))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("اقرأ الرسالة"), "paste box on a new row");

    let lead = "للبيع أرض بحي الملقا مخطط 2456";
    let (status, _, _, page) = call(
        &app,
        form("/listings/read", &format!("text={}", enc(lead)), Some(&me)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        page.contains("value=\"حي الملقا\""),
        "location filled: {page}"
    );
    assert!(page.contains("value=\"2456\""), "plan filled");
    assert!(page.contains(lead), "pasted text kept");
    assert!(page.contains("راجعها ثم اضغط حفظ"));

    // Nothing was saved: the table is still empty.
    let (_, _, _, table) = call(&app, get("/", Some(&me))).await;
    assert!(table.contains("لا توجد عروض هنا بعد"));

    let (_, _, _, page) = call(
        &app,
        form(
            "/listings/read",
            &format!("text={}", enc("عرضين للبيع")),
            Some(&me),
        ),
    )
    .await;
    assert!(page.contains("وجدنا 2 عروض"), "{page}");

    let (_, _, _, page) = call(
        &app,
        form(
            "/listings/read",
            &format!("text={}", enc("مرحبا")),
            Some(&me),
        ),
    )
    .await;
    assert!(page.contains("ما لقينا عرضاً عقارياً"));

    // Signed out, or from another site: no reading.
    let (status, _, _, _) = call(&app, form("/listings/read", "text=x", None)).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn the_web_paste_box_says_when_the_ai_is_off() {
    let (app, inbox) = app().await;
    let me = sign_in(&app, &inbox, "noai@example.com").await;
    let (status, _, _, page) = call(
        &app,
        form(
            "/listings/read",
            &format!("text={}", enc("للبيع أرض")),
            Some(&me),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("عبّئ الخانات يدوياً"), "{page}");
    assert!(page.contains("للبيع أرض"), "text kept to fill by hand");
}

#[tokio::test]
async fn pages_ask_browsers_to_stay_on_https_and_404_wears_the_site_look() {
    let (app, _) = app().await;
    let res = app.clone().oneshot(get("/nope", None)).await.unwrap();
    assert_eq!(
        res.headers()
            .get(header::STRICT_TRANSPORT_SECURITY)
            .map(|v| v.to_str().unwrap()),
        Some("max-age=31536000")
    );
    let html =
        String::from_utf8(res.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    assert!(html.contains("/static/app.css"), "styled: {html}");
}

/// Axum's own refusals (a bad number in the address, a body too big, a form
/// that isn't one) used to reach people as English plain text. Pages get an
/// Arabic page instead, and the apps' API gets its usual JSON error.
#[tokio::test]
async fn broken_requests_get_arabic_answers_everywhere() {
    let (app, inbox) = app().await;
    let cookie = sign_in(&app, &inbox, "breaker@example.com").await;
    let big = format!("offer_type={}", "x".repeat(3 * 1024 * 1024));
    let pages = [
        form("/team/members/abc/remove", "", Some(&cookie)),
        form(
            "/team/invites/99999999999999999999/cancel",
            "",
            Some(&cookie),
        ),
        form("/listings/new", &big, Some(&cookie)),
        Request::post("/listings/new")
            .header(header::CONTENT_TYPE, "text/plain")
            .header(header::COOKIE, &cookie)
            .body(Body::from("nope"))
            .unwrap(),
    ];
    for req in pages {
        let uri = req.uri().to_string();
        let (status, _, _, body) = call(&app, req).await;
        assert!(status.is_client_error(), "{uri}: {status}");
        assert!(
            body.contains("dir=\"rtl\""),
            "{uri}: not an Arabic page: {body:.200}"
        );
        assert!(
            !body.contains("Cannot parse")
                && !body.contains("length limit")
                && !body.contains("Content-Type"),
            "{uri}"
        );
    }

    // The API keeps answering JSON, in Arabic.
    let (status, _, _, body) = call(
        &app,
        Request::get("/api/v1/listings/abc")
            .header(header::AUTHORIZATION, "Bearer nope")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert!(status.is_client_error());
    assert!(body.starts_with('{'), "API answers JSON: {body}");
}

#[tokio::test]
async fn each_offer_has_its_own_page_and_only_complete_ones_reach_search_engines() {
    let (app, inbox) = app().await;
    let me = agent_with_a_site(&app, &inbox).await;
    // Row 1 (from the helper) has no area, so it stays out of search engines.
    let full = format!(
        "offer_type={}&location={}&area={}&price={}&rooms=4&seller={}&status=available",
        enc("أرض للبيع"),
        enc("حي الياسمين"),
        enc("625 م²"),
        enc("2,450,000 ريال"),
        enc("أبو خالد 0500000009"),
    );
    call(&app, form("/listings/new", &full, Some(&me))).await;

    let (status, _, _, home) = call(&app, on_host("alnukhba.localhost", "/")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        home.contains(r#"href="/listing/2""#),
        "cards link to their pages"
    );
    assert!(home.contains(r#"<link rel="canonical" href="http://alnukhba.localhost/">"#));
    assert!(home.contains("application/ld+json") && home.contains("ItemList"));
    assert!(home.contains("عقارات متاحة (2)"), "live count in the title");

    let (status, headers, _, page) =
        call_full(&app, on_host("alnukhba.localhost", "/listing/2")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("<title>أرض للبيع في حي الياسمين، 625 م² | مكتب النخبة العقاري</title>"));
    assert!(page.contains(r#"content="index, follow""#));
    assert!(page.contains("RealEstateListing") && page.contains("BreadcrumbList"));
    assert!(page.contains("2,450,000 ريال") && page.contains("1200012345"));
    assert!(!page.contains("0500000009"), "seller never shown");
    assert!(headers.get("x-robots-tag").is_none());

    let (status, headers, _, thin) =
        call_full(&app, on_host("alnukhba.localhost", "/listing/1")).await;
    assert_eq!(status, StatusCode::OK, "people can still open it");
    assert!(thin.contains(r#"content="noindex, follow""#));
    assert_eq!(headers.get("x-robots-tag").unwrap(), "noindex, follow");
    for private in ["0500000001", "0500000002", "مستعجل"] {
        assert!(!thin.contains(private), "leaked {private}");
    }

    let (_, _, _, sitemap) = call(&app, on_host("alnukhba.localhost", "/sitemap.xml")).await;
    assert!(sitemap.contains("<loc>http://alnukhba.localhost/listing/2</loc>"));
    assert!(!sitemap.contains("/listing/1<"), "thin page left out");
    let (_, _, _, robots) = call(&app, on_host("alnukhba.localhost", "/robots.txt")).await;
    assert!(robots.contains("Allow: /") && !robots.contains("Disallow"));
    assert!(robots.contains("Sitemap: http://alnukhba.localhost/sitemap.xml"));

    for path in ["/listing/99", "/listing/0", "/listing/abc"] {
        let (status, _, _, _) = call(&app, on_host("alnukhba.localhost", path)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }
}
