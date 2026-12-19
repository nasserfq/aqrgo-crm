//! Composition root: wires the modules together. No business logic here.

use std::sync::Arc;

use axum::{
    http::{header, StatusCode},
    middleware,
    response::{Html, IntoResponse, Response},
    routing::get,
    Router,
};
use sqlx::PgPool;

pub mod config;
pub mod telemetry;

pub use config::{Config, WhatsAppConfig};

/// Runs every module's migrations (each in its own schema).
pub async fn migrate(pool: &PgPool) -> anyhow::Result<()> {
    for (schema, m) in [
        (jobs::SCHEMA, &jobs::MIGRATOR),
        (auth::SCHEMA, &auth::MIGRATOR),
        (listings::SCHEMA, &listings::MIGRATOR),
        (telegram::SCHEMA, &telegram::MIGRATOR),
        (whatsapp::SCHEMA, &whatsapp::MIGRATOR),
        (sites::SCHEMA, &sites::MIGRATOR),
        (push::SCHEMA, &push::MIGRATOR),
        (teams::SCHEMA, &teams::MIGRATOR),
    ] {
        common::db::migrate_module(pool, schema, m).await?;
    }
    Ok(())
}

#[derive(Clone)]
pub struct Modules {
    pub auth_web: auth::web::AuthWeb,
    pub listings: listings::ListingsService,
    pub sites: sites::web::SitesWeb,
    pub push: push::PushService,
    pub teams: teams::web::TeamsWeb,
    pub jobs: jobs::Jobs,
    pub telegram_secret: Option<String>,
    pub whatsapp: Option<whatsapp::webhook::HookConfig>,
    /// Reads pasted leads for the app's "paste a lead" box (None without AWS).
    pub extractor: Option<Arc<dyn ai::LeadExtractor>>,
    /// Caps AI reads per person and per office (so one busy office can't use
    /// up the AI for the others). The bots share it, so a person has one
    /// budget whether they paste in the app or message Telegram or WhatsApp.
    pub ai_budget: common::rate_limit::AiBudget,
    pool: PgPool,
}

/// Leaves out the webhook secrets.
impl std::fmt::Debug for Modules {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Modules")
            .field("telegram", &self.telegram_secret.is_some())
            .field("whatsapp", &self.whatsapp.is_some())
            .field("extractor", &self.extractor.is_some())
            .finish_non_exhaustive()
    }
}

impl Modules {
    pub fn new(
        pool: PgPool,
        jobs: jobs::Jobs,
        code_mailer: Arc<dyn auth::CodeMailer>,
        auth_config: auth::AuthConfig,
        web_config: auth::web::WebConfig,
        telegram_secret: Option<String>,
        whatsapp: Option<whatsapp::webhook::HookConfig>,
    ) -> Self {
        let auth = auth::AuthService::new(pool.clone(), code_mailer, auth_config);
        let push = push::PushService::new(pool.clone(), jobs.clone());
        // New rows that arrive by message notify the owner's phones.
        let listings =
            listings::ListingsService::new(pool.clone()).with_listener(Arc::new(push.clone()));
        // Invites are emailed through the same background job as sign-in codes.
        let invites = Arc::new(teams::MailerInviteSender {
            mailer: mailer::Mailer::new(jobs.clone()),
            public_url: web_config.public_url.clone(),
        });
        let teams = teams::web::TeamsWeb::new(
            teams::TeamsService::new(pool.clone(), invites),
            &web_config.public_url,
        );
        let sites = sites::web::SitesWeb::new(
            sites::SitesService::new(pool.clone(), listings.clone()),
            &web_config.public_url,
        );
        Self {
            auth_web: auth::web::AuthWeb::new(auth, web_config),
            listings,
            sites,
            push,
            teams,
            jobs,
            telegram_secret,
            whatsapp,
            extractor: None,
            ai_budget: common::rate_limit::AiBudget::default(),
            pool,
        }
    }
}

const LOGO_SVG: &str = include_str!("../../common/static/logo.svg");
const LOGO_PNG: &[u8] = include_bytes!("../../common/static/logo.png");
const HTMX: &str = include_str!("../../common/static/htmx.min.js");

fn asset(content_type: &'static str, body: impl IntoResponse) -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        body,
    )
}

/// Front-end error reporting: the Sentry browser SDK set up with the
/// server's own DSN, or an empty script while Sentry is off.
async fn browser_telemetry() -> impl IntoResponse {
    let js = sentry::Hub::main()
        .client()
        .and_then(|c| telemetry::browser_script(c.options()))
        .unwrap_or_default();
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "public, max-age=3600"),
        ],
        js,
    )
}

async fn css() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/css; charset=utf-8"),
            // Pages link a versioned URL, so each version can be cached for good.
            (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
        ],
        common::ui::CSS,
    )
}

async fn htmx() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            // The version is in the URL, so it never changes under that name.
            (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
        ],
        HTMX,
    )
}

/// Deletes the signed-in user's account and everything they own, module by
/// module, then the account itself. App Store rules require this in the app.
async fn delete_account(
    axum::extract::State(m): axum::extract::State<Modules>,
    axum::Extension(user): axum::Extension<common::CurrentUser>,
) -> axum::response::Response {
    // An owner's office (its rows and website) goes with their account, so
    // their agents must be removed first.
    match m.teams.service().has_agents(user.id).await {
        Ok(false) => {}
        Ok(true) => {
            return auth::api::error(
                StatusCode::CONFLICT,
                "في مكتبك وسطاء. أزلهم أولاً من صفحة الفريق في الموقع ثم احذف الحساب.",
            )
        }
        Err(e) => {
            tracing::error!(error = %e, user = user.id, "account deletion failed");
            return auth::api::error(StatusCode::INTERNAL_SERVER_ERROR, "حدث خطأ، حاول مرة أخرى");
        }
    }
    let result: Result<(), String> = async {
        let mut tx = m.pool.begin().await.map_err(|e| e.to_string())?;
        teams::TeamsService::forget_user_tx(&mut tx, user.id)
            .await
            .map_err(|e| e.to_string())?;
        push::PushService::forget_owner_tx(&mut tx, user.id)
            .await
            .map_err(|e| e.to_string())?;
        sites::SitesService::forget_owner_tx(&mut tx, user.id)
            .await
            .map_err(|e| e.to_string())?;
        telegram::forget_owner_tx(&mut tx, user.id)
            .await
            .map_err(|e| e.to_string())?;
        listings::ListingsService::forget_owner_tx(&mut tx, user.id)
            .await
            .map_err(|e| e.to_string())?;
        auth::AuthService::delete_user_tx(&mut tx, user.id)
            .await
            .map_err(|e| e.to_string())?;
        tx.commit().await.map_err(|e| e.to_string())
    }
    .await;
    match result {
        Ok(()) => {
            tracing::info!(user = user.id, "account deleted");
            StatusCode::NO_CONTENT.into_response()
        }
        Err(e) => {
            tracing::error!(error = %e, user = user.id, "account deletion failed");
            auth::api::error(StatusCode::INTERNAL_SERVER_ERROR, "حدث خطأ، حاول مرة أخرى")
        }
    }
}

#[derive(serde::Deserialize)]
struct ExtractRequest {
    text: String,
}

/// The most the paste box waits for the AI (Jev + Bedrock + Jev checks).
/// The phone app waits a little longer than this, so it gets this answer
/// instead of giving up on its own. Keep in step with `EXTRACT_TIMEOUT_MS`
/// in `mobile/src/lib/api.ts`.
pub const EXTRACT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(75);

/// The app's "paste a lead" box: the same AI as the Telegram bot reads the
/// text and returns draft rows. Nothing is saved; the app fills its form with
/// a draft and the person checks it before saving.
async fn extract_listings(
    axum::extract::State(m): axum::extract::State<Modules>,
    axum::Extension(user): axum::Extension<common::CurrentUser>,
    axum::Json(r): axum::Json<ExtractRequest>,
) -> axum::response::Response {
    const MAX_CHARS: usize = 4000;
    let text = r.text.trim();
    if text.is_empty() {
        return auth::api::error(StatusCode::UNPROCESSABLE_ENTITY, "الصق نص العرض أولاً");
    }
    if text.chars().count() > MAX_CHARS {
        return auth::api::error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "النص طويل جداً، الصق عرضاً واحداً",
        );
    }
    let Some(extractor) = &m.extractor else {
        return auth::api::error(
            StatusCode::SERVICE_UNAVAILABLE,
            "القراءة الآلية غير متاحة الآن، عبّئ الخانات يدوياً",
        );
    };
    if !m.ai_budget.allow(user.id, user.office) {
        return auth::api::error(StatusCode::TOO_MANY_REQUESTS, "طلبات كثيرة، حاول بعد قليل");
    }
    let read = tokio::time::timeout(
        EXTRACT_TIMEOUT,
        extractor.extract(text, common::dates::today_riyadh()),
    )
    .await;
    match read {
        Ok(Ok(drafts)) => axum::Json(serde_json::json!({ "listings": drafts })).into_response(),
        Err(_) => {
            tracing::warn!("app lead extraction timed out");
            auth::api::error(
                StatusCode::GATEWAY_TIMEOUT,
                "استغرقت القراءة وقتاً طويلاً، حاول مرة أخرى أو عبّئ الخانات يدوياً",
            )
        }
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "app lead extraction failed");
            auth::api::error(
                StatusCode::BAD_GATEWAY,
                "تعذرت قراءة النص الآن، حاول مرة أخرى أو عبّئ الخانات يدوياً",
            )
        }
    }
}

/// Adds baseline security headers to every HTTP response.
async fn security_headers(
    req: axum::extract::Request,
    next: middleware::Next,
) -> axum::response::Response {
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.insert(
        header::X_FRAME_OPTIONS,
        header::HeaderValue::from_static("DENY"),
    );
    h.entry(header::X_CONTENT_TYPE_OPTIONS)
        .or_insert_with(|| header::HeaderValue::from_static("nosniff"));
    h.insert(
        header::REFERRER_POLICY,
        header::HeaderValue::from_static("strict-origin-when-cross-origin"),
    );
    h.entry(header::CONTENT_SECURITY_POLICY).or_insert_with(|| {
        header::HeaderValue::from_static(
            "frame-ancestors 'none'; object-src 'none'; base-uri 'self'",
        )
    });
    res
}

/// Tags errors with the office and person behind the request, so Sentry
/// shows which offices a problem touches (ids only, no names or emails).
async fn tag_office(
    req: axum::extract::Request,
    next: middleware::Next,
) -> axum::response::Response {
    if let Some(user) = req.extensions().get::<common::CurrentUser>() {
        let (office, id) = (user.office.to_string(), user.id.to_string());
        sentry::configure_scope(|scope| {
            scope.set_tag("office_id", &office);
            scope.set_user(Some(sentry::User {
                id: Some(id),
                ..Default::default()
            }));
        });
    }
    next.run(req).await
}

/// Prevents browsers and intermediate proxies from caching authenticated pages.
async fn no_store(req: axum::extract::Request, next: middleware::Next) -> axum::response::Response {
    let mut res = next.run(req).await;
    res.headers_mut()
        .entry(header::CACHE_CONTROL)
        .or_insert_with(|| header::HeaderValue::from_static("private, no-store"));
    res
}

/// Any address no route answers: an Arabic page with a way home, never the
/// API's JSON or a blank body.
async fn page_not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        Html(concat!(
            "<!doctype html><html lang=\"ar\" dir=\"rtl\"><head><meta charset=\"utf-8\">",
            "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">",
            "<title>الصفحة غير موجودة</title></head>",
            "<body style=\"font-family:system-ui,sans-serif;padding:3rem 1rem;text-align:center\">",
            "<h1>الصفحة غير موجودة</h1><p>تأكد من الرابط أو ارجع إلى الصفحة الرئيسية.</p>",
            "<p><a href=\"/\">الصفحة الرئيسية</a></p></body></html>"
        )),
    )
        .into_response()
}

/// The full HTTP app.
pub fn router(m: &Modules) -> Router {
    let protected = listings::web::router(m.listings.clone())
        .merge(auth::web::account_router(m.auth_web.clone()))
        .merge(sites::web::settings_router(m.sites.clone()))
        .merge(teams::web::router(m.teams.clone()))
        .route_layer(middleware::from_fn(no_store))
        .route_layer(middleware::from_fn(tag_office))
        // Runs after sign-in: puts the person in their office.
        .route_layer(middleware::from_fn_with_state(
            m.teams.clone(),
            teams::web::place_in_office,
        ))
        .route_layer(middleware::from_fn_with_state(
            m.auth_web.clone(),
            auth::web::require_user,
        ))
        .route_layer(middleware::from_fn(auth::web::reject_cross_site));

    // JSON API for the iOS and Android apps (bearer tokens, no cookies).
    let api = listings::api::router(m.listings.clone())
        .merge(push::api::router(m.push.clone()))
        .merge(teams::api::router(m.teams.service().clone()))
        .merge(auth::api::account_router(m.auth_web.clone()))
        .merge(
            Router::new()
                .route("/api/v1/me", axum::routing::delete(delete_account))
                .route(
                    "/api/v1/listings/extract",
                    axum::routing::post(extract_listings),
                )
                .with_state(m.clone()),
        )
        .route_layer(middleware::from_fn(tag_office))
        .route_layer(middleware::from_fn_with_state(
            m.teams.clone(),
            teams::web::place_in_office,
        ))
        .route_layer(middleware::from_fn_with_state(
            m.auth_web.clone(),
            auth::api::require_token,
        ));

    let mut app = Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/static/app.css", get(css))
        .route("/static/htmx-2.0.4.js", get(htmx))
        .route("/telemetry.js", get(browser_telemetry))
        .route(
            "/static/logo.svg",
            get(|| async { asset("image/svg+xml", LOGO_SVG) }),
        )
        .route(
            "/favicon.ico",
            get(|| async { asset("image/svg+xml", LOGO_SVG) }),
        )
        .route(
            "/static/logo.png",
            get(|| async { asset("image/png", LOGO_PNG) }),
        )
        // Cookie-based forms refuse cross-site posts (login CSRF and the like).
        .merge(
            auth::web::public_router(m.auth_web.clone())
                .layer(middleware::from_fn(auth::web::reject_cross_site)),
        )
        // Apple posts its answer from its own site; see `apple_callback_router`.
        .merge(auth::web::apple_callback_router(m.auth_web.clone()))
        .merge(sites::web::public_router(m.sites.clone()))
        .merge(teams::web::public_router(m.teams.clone()))
        .merge(protected)
        .merge(auth::api::public_router(m.auth_web.clone()))
        .merge(api);

    if let Some(secret) = &m.telegram_secret {
        app = app.merge(telegram::webhook::router(
            m.jobs.clone(),
            m.pool.clone(),
            secret.clone(),
        ));
    }
    if let Some(hook) = &m.whatsapp {
        app = app.merge(whatsapp::webhook::router(
            m.jobs.clone(),
            m.pool.clone(),
            hook.clone(),
        ));
    }
    // Agents' sites at <slug>.<domain> are answered before any CRM route.
    app.fallback(page_not_found)
        .layer(middleware::from_fn_with_state(
            m.sites.clone(),
            sites::web::subdomain,
        ))
        .layer(middleware::from_fn(security_headers))
        // gzip or brotli for clients that ask (every browser): pages, CSS and
        // JSON shrink 5 to 40 times, and nothing in front of us compresses.
        .layer(
            tower_http::compression::CompressionLayer::new()
                .quality(tower_http::CompressionLevel::Fastest),
        )
        .layer(tower_http::trace::TraceLayer::new_for_http())
        // Sentry: one hub per request (so breadcrumbs don't mix between users)
        // and the request's method and route on each error (headers and query strings are scrubbed).
        .layer(sentry::integrations::tower::SentryHttpLayer::new())
        .layer(sentry::integrations::tower::NewSentryLayer::<
            axum::extract::Request,
        >::new_from_top())
}
