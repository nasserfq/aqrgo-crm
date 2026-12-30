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
mod erasure_log;
mod privacy;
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
    /// File of deleted accounts, outside the database and its backups, so a
    /// restore can't bring them back (see `erasure_log`). None: not kept.
    pub erasure_log: Option<std::path::PathBuf>,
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

/// Lets `teams` accept an invite sent to any address a person signs in with.
struct AuthSignInEmails(auth::AuthService);

#[async_trait::async_trait]
impl teams::SignInEmails for AuthSignInEmails {
    async fn other_sign_in_emails(&self, user_id: i64) -> Result<Vec<String>, String> {
        self.0
            .other_sign_in_emails(user_id)
            .await
            .map_err(|e| e.to_string())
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
            teams::TeamsService::new(pool.clone(), invites)
                .with_sign_in_emails(Arc::new(AuthSignInEmails(auth.clone()))),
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
            erasure_log: None,
            pool,
        }
    }
}

impl Modules {
    /// PDPL retention sweep for the modules whose records outlive their use:
    /// old sign-in codes, expired sessions and links, finished invites.
    /// (Bot drafts, seen-message ids and finished jobs have their own
    /// seven-day sweeps.) See `docs/privacy/pdpl.md`.
    pub async fn retention_sweep(&self) -> Result<(), String> {
        self.auth_web
            .service
            .cleanup()
            .await
            .map_err(|e| e.to_string())?;
        self.teams
            .service()
            .cleanup()
            .await
            .map_err(|e| e.to_string())
    }

    /// Deletes again every account in the erasure log that is back in the
    /// database, which happens after a restore from a backup older than the
    /// deletion. Run on start; returns how many accounts it deleted. An
    /// account counts as the same one only if its id and creation time both
    /// match, so a new account that reuses an id is left alone.
    pub async fn replay_erasures(&self, log: &std::path::Path) -> Result<usize, String> {
        let erasures = erasure_log::recent(log, chrono::Utc::now())
            .map_err(|e| format!("erasure log: {e}"))?;
        let mut erased = 0;
        for e in erasures {
            let created = self
                .auth_web
                .service
                .created_at(e.user_id)
                .await
                .map_err(|e| e.to_string())?;
            if created.map(|c| c.timestamp_micros()) == Some(e.created_micros) {
                privacy::erase_user(self, e.user_id).await?;
                tracing::warn!(
                    user = e.user_id,
                    "deleted account came back from a backup; deleted it again"
                );
                erased += 1;
            }
        }
        Ok(erased)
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
    match read_lead(&m, &user, &r.text).await {
        Ok(drafts) => axum::Json(serde_json::json!({ "listings": drafts })).into_response(),
        Err((status, msg)) => auth::api::error(status, msg),
    }
}

#[derive(serde::Deserialize)]
struct PasteForm {
    text: String,
}

/// The web form's paste box: same reading as the apps, then the new-row form
/// comes back filled for the person to check and save.
async fn read_paste(
    axum::extract::State(m): axum::extract::State<Modules>,
    axum::Extension(user): axum::Extension<common::CurrentUser>,
    axum::Form(f): axum::Form<PasteForm>,
) -> axum::response::Response {
    let read = read_lead(&m, &user, &f.text)
        .await
        .map_err(|(_, msg)| msg.to_string());
    listings::web::read_paste_page(user, f.text, read)
}

/// Reads one pasted lead with the AI (Jev + Bedrock), within the person's
/// AI budget and [`EXTRACT_TIMEOUT`]. Errors carry an Arabic message.
async fn read_lead(
    m: &Modules,
    user: &common::CurrentUser,
    text: &str,
) -> Result<Vec<listings::ListingInput>, (StatusCode, &'static str)> {
    let text = text.trim();
    if text.is_empty() {
        return Err((StatusCode::UNPROCESSABLE_ENTITY, "الصق نص العرض أولاً"));
    }
    if text.chars().count() > listings::web::PASTE_MAX_CHARS {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "النص طويل جداً، الصق عرضاً واحداً",
        ));
    }
    let Some(extractor) = &m.extractor else {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "القراءة الآلية غير متاحة الآن، عبّئ الخانات يدوياً",
        ));
    };
    if !m.ai_budget.allow(user.id, user.office) {
        return Err((StatusCode::TOO_MANY_REQUESTS, "طلبات كثيرة، حاول بعد قليل"));
    }
    let read = tokio::time::timeout(
        EXTRACT_TIMEOUT,
        extractor.extract(text, common::dates::today_riyadh()),
    )
    .await;
    match read {
        Ok(Ok(drafts)) => Ok(drafts),
        Err(_) => {
            tracing::warn!("lead extraction timed out");
            Err((
                StatusCode::GATEWAY_TIMEOUT,
                "استغرقت القراءة وقتاً طويلاً، حاول مرة أخرى أو عبّئ الخانات يدوياً",
            ))
        }
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "lead extraction failed");
            Err((
                StatusCode::BAD_GATEWAY,
                "تعذرت قراءة النص الآن، حاول مرة أخرى أو عبّئ الخانات يدوياً",
            ))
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
    // Browsers only heed this over HTTPS; it keeps later visits off plain HTTP.
    // No includeSubDomains: agents' sites live on subdomains with their own TLS.
    h.entry(header::STRICT_TRANSPORT_SECURITY)
        .or_insert_with(|| header::HeaderValue::from_static("max-age=31536000"));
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

/// Axum's own refusals (a path or query that doesn't parse, a body over the
/// size limit, a form with the wrong type) come as English plain text. Turn
/// them into an Arabic page, or the API's usual JSON error for the apps.
async fn friendly_errors(req: axum::extract::Request, next: middleware::Next) -> Response {
    let api = req.uri().path().starts_with("/api/");
    let res = next.run(req).await;
    let status = res.status();
    let plain = res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_none_or(|v| v.starts_with("text/plain"));
    let (title, message) = match status {
        StatusCode::PAYLOAD_TOO_LARGE => (
            "النص طويل جداً",
            "ما أرسلته أطول من المسموح، فلم يُحفظ شيء. ارجع واختصره ثم حاول مرة أخرى.",
        ),
        StatusCode::METHOD_NOT_ALLOWED => (
            "الرابط لا يُفتح هكذا",
            "هذا الرابط يعمل من زرّه داخل الصفحة فقط. ارجع وجرّب من هناك.",
        ),
        StatusCode::BAD_REQUEST
        | StatusCode::UNSUPPORTED_MEDIA_TYPE
        | StatusCode::UNPROCESSABLE_ENTITY => (
            "الطلب غير صحيح",
            "الرابط ناقص أو فيه خطأ. ارجع وجرّب مرة أخرى، أو افتح الصفحة الرئيسية.",
        ),
        _ => return res,
    };
    if !plain {
        return res;
    }
    if api {
        (status, axum::Json(serde_json::json!({ "error": title }))).into_response()
    } else {
        (status, Html(common::ui::error_html(title, message))).into_response()
    }
}

/// Any address no route answers: an Arabic page with a way home, never the
/// API's JSON or a blank body.
async fn page_not_found() -> Response {
    (StatusCode::NOT_FOUND, Html(common::ui::not_found_html())).into_response()
}

/// The full HTTP app.
pub fn router(m: &Modules) -> Router {
    let protected = listings::web::router(m.listings.clone())
        .merge(auth::web::account_router(m.auth_web.clone()))
        .merge(sites::web::settings_router(m.sites.clone()))
        .merge(teams::web::router(m.teams.clone()))
        .merge(
            Router::new()
                .route("/account/export.json", get(privacy::export_json))
                .route("/listings/read", axum::routing::post(read_paste))
                .route(
                    "/account/delete",
                    axum::routing::post(privacy::delete_account_web),
                )
                .with_state(m.clone()),
        )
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
                .route(
                    "/api/v1/me",
                    axum::routing::delete(privacy::delete_account_api),
                )
                .route("/api/v1/me/export", get(privacy::export_json))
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
        .layer(middleware::from_fn(friendly_errors))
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
