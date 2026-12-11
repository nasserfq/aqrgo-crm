#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test: a failed step should fail the test"
)]

//! Offices end to end: an owner invites an agent by email, the agent accepts
//! on the web, and both work in one table through the web and the app API.

use std::sync::{Arc, Mutex};

use axum::{
    body::Body,
    http::{header, Method, Request, StatusCode},
    Router,
};
use http_body_util::BodyExt;
use serde_json::{json, Value};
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

struct World {
    app: Router,
    inbox: Inbox,
    pool: sqlx::PgPool,
}

async fn world() -> World {
    let pool = testkit::fresh_pool().await;
    app::migrate(&pool).await.unwrap();
    let inbox = Inbox::default();
    let web = auth::web::WebConfig {
        public_url: "http://localhost".into(),
        google: None,
        telegram_bot: None,
        whatsapp_number: None,
        apple_web_client_id: None,
    };
    let modules = app::Modules::new(
        pool.clone(),
        jobs::Jobs::new(pool.clone()),
        Arc::new(inbox.clone()),
        auth::AuthConfig::default(),
        web,
        None,
        None,
    );
    World {
        app: app::router(&modules),
        inbox,
        pool,
    }
}

struct Reply {
    status: StatusCode,
    location: String,
    set_cookie: Vec<String>,
    text: String,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap_or(Value::Null)
    }
}

async fn send(app: &Router, req: Request<Body>) -> Reply {
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let location = res
        .headers()
        .get(header::LOCATION)
        .map(|v| v.to_str().unwrap().to_string())
        .unwrap_or_default();
    let set_cookie = res
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap().to_string())
        .collect();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    Reply {
        status,
        location,
        set_cookie,
        text: String::from_utf8_lossy(&bytes).into_owned(),
    }
}

async fn api(app: &Router, method: Method, uri: &str, token: &str, body: Option<Value>) -> Reply {
    let b = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {token}"));
    let req = match body {
        Some(v) => b
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(v.to_string())),
        None => b.body(Body::empty()),
    }
    .unwrap();
    send(app, req).await
}

/// A browser request with the session cookie (the app token is the same session).
async fn web(app: &Router, method: Method, uri: &str, cookies: &str, form: Option<&str>) -> Reply {
    let b = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, "localhost")
        .header(header::COOKIE, cookies);
    let req = match form {
        Some(f) => b
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(f.to_string())),
        None => b.body(Body::empty()),
    }
    .unwrap();
    send(app, req).await
}

async fn sign_in(w: &World, email: &str) -> String {
    let req = |uri: &str, body: Value| {
        Request::builder()
            .method(Method::POST)
            .uri(uri)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    };
    send(&w.app, req("/api/v1/auth/code", json!({ "email": email }))).await;
    let code = w.inbox.0.lock().unwrap().take().expect("code emailed");
    let r = send(
        &w.app,
        req(
            "/api/v1/auth/verify",
            json!({ "email": email, "code": code }),
        ),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    r.json()["token"].as_str().unwrap().to_string()
}

/// The token in the newest invite email's link.
async fn emailed_invite_token(pool: &sqlx::PgPool, to: &str) -> String {
    let text: String = sqlx::query_scalar(
        "SELECT payload->>'text' FROM jobs.jobs
          WHERE kind = 'send_email' AND payload->>'to' = $1
          ORDER BY id DESC LIMIT 1",
    )
    .bind(to)
    .fetch_one(pool)
    .await
    .unwrap();
    let at = text.find("/join/").expect("invite link in the email") + "/join/".len();
    text[at..]
        .chars()
        .take_while(char::is_ascii_alphanumeric)
        .collect()
}

/// Owner and agent signed in, the agent already in the owner's office.
async fn office(w: &World) -> (String, String) {
    let owner = sign_in(w, "owner@office.sa").await;
    let agent = sign_in(w, "agent@office.sa").await;
    let owner_cookie = format!("aqrgo_session={owner}");
    let agent_cookie = format!("aqrgo_session={agent}");

    let r = web(
        &w.app,
        Method::POST,
        "/team/invite",
        &owner_cookie,
        Some("email=Agent%40office.sa"),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(r.text.contains("agent@office.sa"));

    // The emailed link keeps its token in a cookie and opens the invite.
    let token = emailed_invite_token(&w.pool, "agent@office.sa").await;
    let r = web(&w.app, Method::GET, &format!("/join/{token}"), "", None).await;
    assert_eq!(r.location, "/team/join");
    let join_cookie = r.set_cookie[0].split(';').next().unwrap().to_string();
    let cookies = format!("{agent_cookie}; {join_cookie}");

    // Signed in, the home page sends them back to the invite.
    let r = web(&w.app, Method::GET, "/", &cookies, None).await;
    assert_eq!(r.location, "/team/join");
    let r = web(&w.app, Method::GET, "/team/join", &cookies, None).await;
    assert!(r.text.contains("قبول الدعوة"), "{}", r.text);
    let r = web(&w.app, Method::POST, "/team/join", &cookies, Some("")).await;
    assert_eq!(
        (r.status, r.location.as_str()),
        (StatusCode::SEE_OTHER, "/"),
        "{}",
        r.text
    );
    (owner, agent)
}

#[tokio::test]
async fn an_invited_agent_works_in_the_owners_table() {
    let w = world().await;
    let (owner, agent) = office(&w).await;

    let r = api(&w.app, Method::GET, "/api/v1/team", &agent, None).await;
    assert_eq!(r.json()["role"], "agent");
    assert_eq!(r.json()["office_name"], "مكتب owner");
    let r = api(&w.app, Method::GET, "/api/v1/me", &agent, None).await;
    assert_eq!(r.json()["role"], "agent");

    let theirs = api(
        &w.app,
        Method::POST,
        "/api/v1/listings",
        &owner,
        Some(json!({ "offer_type": "أرض للبيع", "location": "الملقا" })),
    )
    .await
    .json();
    let mine = api(
        &w.app,
        Method::POST,
        "/api/v1/listings",
        &agent,
        Some(json!({ "offer_type": "فيلا للبيع", "location": "حطين" })),
    )
    .await
    .json();
    assert_eq!(
        (theirs["number"].as_str(), mine["number"].as_str()),
        (Some("١"), Some("٢"))
    );
    assert_eq!(mine["added_by_name"], "agent");

    let rows = api(&w.app, Method::GET, "/api/v1/listings", &agent, None)
        .await
        .json();
    let rows = rows["listings"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    let can_edit = |id: &Value| rows.iter().find(|r| r["id"] == *id).unwrap()["can_edit"].clone();
    assert_eq!(can_edit(&mine["id"]), true);
    assert_eq!(can_edit(&theirs["id"]), false);

    let r = api(
        &w.app,
        Method::PUT,
        &format!("/api/v1/listings/{}", theirs["id"]),
        &agent,
        Some(json!({ "location": "مسروق" })),
    )
    .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = api(
        &w.app,
        Method::DELETE,
        &format!("/api/v1/listings/{}", theirs["id"]),
        &agent,
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = api(
        &w.app,
        Method::PUT,
        &format!("/api/v1/listings/{}", mine["id"]),
        &owner,
        Some(json!({ "offer_type": "فيلا للبيع", "location": "النرجس" })),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "the owner edits any row");

    // On the web, the agent sees the owner's row read-only, and no website settings.
    let cookie = format!("aqrgo_session={agent}");
    let r = web(
        &w.app,
        Method::GET,
        &format!("/listings/{}", theirs["id"]),
        &cookie,
        None,
    )
    .await;
    assert!(
        r.text.contains("<fieldset class=\"plain\" disabled>"),
        "{}",
        r.text
    );
    assert!(!r.text.contains("حذف العرض"));
    let r = web(&w.app, Method::GET, "/site", &cookie, None).await;
    assert_eq!(r.location, "/team");
}

#[tokio::test]
async fn an_owner_with_agents_cannot_delete_their_account_until_they_remove_them() {
    let w = world().await;
    let (owner, agent) = office(&w).await;
    let r = api(&w.app, Method::DELETE, "/api/v1/me", &owner, None).await;
    assert_eq!(r.status, StatusCode::CONFLICT);

    let agent_id = api(&w.app, Method::GET, "/api/v1/me", &agent, None)
        .await
        .json()["id"]
        .clone();
    let r = web(
        &w.app,
        Method::POST,
        &format!("/team/members/{agent_id}/remove"),
        &format!("aqrgo_session={owner}"),
        Some(""),
    )
    .await;
    assert_eq!(r.location, "/team");
    let r = api(&w.app, Method::GET, "/api/v1/team", &agent, None).await;
    assert_eq!(r.json()["role"], "owner", "back in their own office");

    let r = api(&w.app, Method::DELETE, "/api/v1/me", &owner, None).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn an_agent_who_leaves_keeps_their_own_table_and_the_office_keeps_their_rows() {
    let w = world().await;
    let agent = sign_in(&w, "agent@office.sa").await;
    api(
        &w.app,
        Method::POST,
        "/api/v1/listings",
        &agent,
        Some(json!({ "location": "قبل الانضمام" })),
    )
    .await;
    let (owner, agent) = {
        // `office` signs both in again; the agent's earlier row stays in their own office.
        office(&w).await
    };
    api(
        &w.app,
        Method::POST,
        "/api/v1/listings",
        &agent,
        Some(json!({ "location": "للمكتب" })),
    )
    .await;
    let in_office = api(&w.app, Method::GET, "/api/v1/listings", &agent, None)
        .await
        .json();
    assert_eq!(in_office["listings"].as_array().unwrap().len(), 1);

    let r = web(
        &w.app,
        Method::POST,
        "/team/leave",
        &format!("aqrgo_session={agent}"),
        Some(""),
    )
    .await;
    assert_eq!(r.location, "/");
    let own = api(&w.app, Method::GET, "/api/v1/listings", &agent, None)
        .await
        .json();
    assert_eq!(own["listings"][0]["location"], "قبل الانضمام");
    let office_rows = api(&w.app, Method::GET, "/api/v1/listings", &owner, None)
        .await
        .json();
    assert_eq!(office_rows["listings"][0]["location"], "للمكتب");
}

// ---------- isolation: every way into another office's rows is refused ----------

/// Two unrelated offices with one row each. Returns (a, b, b's row id).
async fn two_offices(w: &World) -> (String, String, Value) {
    let a = sign_in(w, "a@one.sa").await;
    let b = sign_in(w, "b@two.sa").await;
    api(
        &w.app,
        Method::POST,
        "/api/v1/listings",
        &a,
        Some(json!({ "location": "سر المكتب الأول" })),
    )
    .await;
    let row = api(
        &w.app,
        Method::POST,
        "/api/v1/listings",
        &b,
        Some(json!({ "location": "سر المكتب الثاني" })),
    )
    .await
    .json();
    (a, b, row["id"].clone())
}

#[tokio::test]
async fn the_app_api_never_reaches_another_offices_rows() {
    let w = world().await;
    let (a, b, theirs) = two_offices(&w).await;
    let uri = format!("/api/v1/listings/{theirs}");

    let list = api(&w.app, Method::GET, "/api/v1/listings", &a, None).await;
    assert!(!list.text.contains("المكتب الثاني"));
    let list = api(
        &w.app,
        Method::GET,
        "/api/v1/listings?q=%D8%A7%D9%84%D8%AB%D8%A7%D9%86%D9%8A",
        &a,
        None,
    )
    .await;
    assert!(!list.text.contains("المكتب الثاني"), "not by search either");
    assert_eq!(
        api(&w.app, Method::GET, &uri, &a, None).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        api(
            &w.app,
            Method::PUT,
            &uri,
            &a,
            Some(json!({ "location": "x" }))
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        api(&w.app, Method::DELETE, &uri, &a, None).await.status,
        StatusCode::NOT_FOUND
    );

    // Choosing the other office is checked against memberships, not trusted.
    let b_office = api(&w.app, Method::GET, "/api/v1/me", &b, None)
        .await
        .json()["office"]
        .clone();
    let r = api(
        &w.app,
        Method::POST,
        &format!("/api/v1/offices/{b_office}/switch"),
        &a,
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let team = api(&w.app, Method::GET, "/api/v1/team", &a, None).await;
    assert!(!team.text.contains("b@two.sa"));

    let still = api(&w.app, Method::GET, &uri, &b, None).await.json();
    assert_eq!(still["location"], "سر المكتب الثاني");
}

#[tokio::test]
async fn the_web_pages_never_reach_another_offices_rows() {
    let w = world().await;
    let (a, b, theirs) = two_offices(&w).await;
    let a_cookie = format!("aqrgo_session={a}");

    for page in ["/", "/rows", "/export.csv"] {
        let r = web(&w.app, Method::GET, page, &a_cookie, None).await;
        assert!(
            r.text.contains("المكتب الأول"),
            "{page} shows the office's own rows"
        );
        assert!(
            !r.text.contains("المكتب الثاني"),
            "{page} leaks another office"
        );
    }
    let r = web(
        &w.app,
        Method::GET,
        &format!("/listings/{theirs}"),
        &a_cookie,
        None,
    )
    .await;
    assert!(!r.text.contains("المكتب الثاني"));
    web(
        &w.app,
        Method::POST,
        &format!("/listings/{theirs}"),
        &a_cookie,
        Some("location=x"),
    )
    .await;
    web(
        &w.app,
        Method::POST,
        &format!("/listings/{theirs}/delete"),
        &a_cookie,
        Some(""),
    )
    .await;

    let b_me = api(&w.app, Method::GET, "/api/v1/me", &b, None)
        .await
        .json();
    let r = web(
        &w.app,
        Method::POST,
        "/team/switch",
        &a_cookie,
        Some(&format!("office={}", b_me["office"])),
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    web(
        &w.app,
        Method::POST,
        &format!("/team/members/{}/remove", b_me["id"]),
        &a_cookie,
        Some(""),
    )
    .await;

    let still = api(
        &w.app,
        Method::GET,
        &format!("/api/v1/listings/{theirs}"),
        &b,
        None,
    )
    .await
    .json();
    assert_eq!(
        still["location"], "سر المكتب الثاني",
        "untouched by the other office"
    );
    let team = api(&w.app, Method::GET, "/api/v1/team", &b, None)
        .await
        .json();
    assert_eq!(team["members"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn someone_in_two_offices_sees_only_the_one_they_work_in() {
    let w = world().await;
    let (owner, agent) = office(&w).await; // the agent now works in the owner's office
    api(
        &w.app,
        Method::POST,
        "/api/v1/listings",
        &agent,
        Some(json!({ "location": "للمكتب" })),
    )
    .await;

    let me = api(&w.app, Method::GET, "/api/v1/team", &agent, None)
        .await
        .json();
    let offices = me["offices"].as_array().unwrap();
    assert_eq!(offices.len(), 2);
    let personal = offices.iter().find(|o| o["role"] == "owner").unwrap()["id"].clone();

    let r = api(
        &w.app,
        Method::POST,
        &format!("/api/v1/offices/{personal}/switch"),
        &agent,
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let rows = api(&w.app, Method::GET, "/api/v1/listings", &agent, None)
        .await
        .json();
    assert!(
        rows["listings"].as_array().unwrap().is_empty(),
        "the office's rows stay in the office"
    );
    let rows = api(&w.app, Method::GET, "/api/v1/listings", &owner, None)
        .await
        .json();
    assert_eq!(rows["listings"][0]["location"], "للمكتب");
}
