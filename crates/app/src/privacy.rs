//! The person's own data rights under Saudi PDPL, across modules: a full
//! export of what AQRGO keeps about them, and deleting their account.
//! Both live here because only `app` sees every module; each module hands
//! over or deletes its own data through its public API. See
//! `docs/privacy/pdpl.md` for what is kept, why, and for how long.

use axum::{
    extract::State,
    http::{header, StatusCode},
    response::{Html, IntoResponse, Response},
    Extension, Json,
};
use axum_extra::extract::cookie::{Cookie, CookieJar};
use common::CurrentUser;

use crate::Modules;

/// Why an account could not be deleted.
#[derive(Debug)]
pub(crate) enum DeleteError {
    /// The person owns an office that still has agents.
    HasAgents,
    Failed(String),
}

/// Deletes the person's account and everything they own, module by module,
/// in one transaction, then the account itself (a hard delete). Rows they
/// added in someone else's office stay with that office, which owns them.
pub(crate) async fn erase_account(m: &Modules, user: &CurrentUser) -> Result<(), DeleteError> {
    // An owner's office (its rows and website) goes with their account, so
    // their agents must be removed first.
    erase(m, user.id, Agents::Refuse).await?;
    tracing::info!(user = user.id, "account deleted");
    Ok(())
}

/// What to do when the account's office still has agents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Agents {
    /// The person asked to delete: they must remove their agents first.
    Refuse,
    /// The deletion already happened once (a restored backup): redo it.
    DeleteAnyway,
}

/// The deletion itself. With an erasure log configured, the deletion is
/// written there before the transaction commits, so a restored backup can
/// never bring back an account whose deletion was confirmed to the person.
pub(crate) async fn erase_user(m: &Modules, user_id: i64) -> Result<(), String> {
    erase(m, user_id, Agents::DeleteAnyway)
        .await
        .map_err(|e| match e {
            DeleteError::HasAgents => "office has agents".to_string(),
            DeleteError::Failed(e) => e,
        })
}

async fn erase(m: &Modules, user_id: i64, agents: Agents) -> Result<(), DeleteError> {
    let failed = |e: String| DeleteError::Failed(e);
    let mut tx = m.pool.begin().await.map_err(|e| failed(e.to_string()))?;
    // Checked under the office's lock, inside this transaction, so an invite
    // accepted at the same moment can't add an agent after the check.
    let has_agents = teams::TeamsService::lock_office_tx(&mut tx, user_id)
        .await
        .map_err(|e| failed(e.to_string()))?;
    if has_agents && agents == Agents::Refuse {
        return Err(DeleteError::HasAgents);
    }
    erase_rest(m, user_id, &mut tx).await.map_err(failed)?;
    tx.commit().await.map_err(|e| failed(e.to_string()))
}

async fn erase_rest(
    m: &Modules,
    user_id: i64,
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
) -> Result<(), String> {
    teams::TeamsService::forget_user_tx(tx, user_id)
        .await
        .map_err(|e| e.to_string())?;
    push::PushService::forget_owner_tx(tx, user_id)
        .await
        .map_err(|e| e.to_string())?;
    sites::SitesService::forget_owner_tx(tx, user_id)
        .await
        .map_err(|e| e.to_string())?;
    telegram::forget_owner_tx(tx, user_id)
        .await
        .map_err(|e| e.to_string())?;
    listings::ListingsService::forget_owner_tx(tx, user_id)
        .await
        .map_err(|e| e.to_string())?;
    let created_at = auth::AuthService::delete_user_tx(tx, user_id)
        .await
        .map_err(|e| e.to_string())?;
    if let (Some(path), Some(created_at)) = (&m.erasure_log, created_at) {
        crate::erasure_log::append(path, user_id, created_at)
            .map_err(|e| format!("erasure log: {e}"))?;
    }
    Ok(())
}

const HAS_AGENTS: &str = "في مكتبك وسطاء. أزلهم أولاً من صفحة الفريق في الموقع ثم احذف الحساب.";
const TRY_AGAIN: &str = "حدث خطأ، حاول مرة أخرى";

/// `DELETE /api/v1/me` for the phone and desktop apps (App Store rules
/// require deleting the account from inside the app).
pub(crate) async fn delete_account_api(
    State(m): State<Modules>,
    Extension(user): Extension<CurrentUser>,
) -> Response {
    match erase_account(&m, &user).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(DeleteError::HasAgents) => auth::api::error(StatusCode::CONFLICT, HAS_AGENTS),
        Err(DeleteError::Failed(e)) => {
            tracing::error!(error = %e, user = user.id, "account deletion failed");
            auth::api::error(StatusCode::INTERNAL_SERVER_ERROR, TRY_AGAIN)
        }
    }
}

/// `POST /account/delete` from the account page: deletes the account, signs
/// the browser out and goes to the front page.
pub(crate) async fn delete_account_web(
    State(m): State<Modules>,
    Extension(user): Extension<CurrentUser>,
    jar: CookieJar,
) -> Response {
    match erase_account(&m, &user).await {
        Ok(()) => (
            jar.remove(Cookie::build(auth::web::SESSION_COOKIE).path("/").build()),
            (StatusCode::SEE_OTHER, [(header::LOCATION, "/?deleted=1")]),
        )
            .into_response(),
        Err(DeleteError::HasAgents) => message_page(StatusCode::CONFLICT, HAS_AGENTS),
        Err(DeleteError::Failed(e)) => {
            tracing::error!(error = %e, user = user.id, "account deletion failed");
            message_page(StatusCode::INTERNAL_SERVER_ERROR, TRY_AGAIN)
        }
    }
}

fn message_page(status: StatusCode, text: &str) -> Response {
    (
        status,
        Html(format!(
            concat!(
                "<!doctype html><html lang=\"ar\" dir=\"rtl\"><head><meta charset=\"utf-8\">",
                "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">",
                "<title>حذف الحساب</title></head>",
                "<body style=\"font-family:system-ui,sans-serif;padding:3rem 1rem;text-align:center\">",
                "<h1>لم يُحذف الحساب</h1><p>{}</p><p><a href=\"/account\">رجوع إلى حسابي</a></p>",
                "</body></html>"
            ),
            text
        )),
    )
        .into_response()
}

/// Everything AQRGO keeps about the person, in one JSON file.
#[derive(Debug, serde::Serialize)]
struct Export {
    exported_at: chrono::DateTime<chrono::Utc>,
    notice: &'static str,
    account: Option<auth::AccountRecord>,
    offices: Vec<teams::OfficeChoice>,
    /// Rows of their personal office (rows they added in other offices
    /// belong to those offices).
    listings: Vec<listings::Listing>,
    site: Option<sites::Site>,
    /// Phones registered for notifications.
    notification_devices: usize,
}

const NOTICE: &str = "نسخة من بياناتك الشخصية في AQRGO حسب نظام حماية البيانات الشخصية. \
الأرقام السرية ورموز الدخول محفوظة عندنا مشفرة فقط ولا تظهر هنا.";

/// `GET /account/export.json` (web) and `GET /api/v1/me/export` (apps): the
/// PDPL right of access and of a copy, as a download.
pub(crate) async fn export_json(
    State(m): State<Modules>,
    Extension(user): Extension<CurrentUser>,
) -> Response {
    match build_export(&m, &user).await {
        Ok(export) => (
            [(
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"aqrgo-my-data.json\"",
            )],
            Json(export),
        )
            .into_response(),
        Err(e) => {
            tracing::error!(error = %e, user = user.id, "data export failed");
            (StatusCode::INTERNAL_SERVER_ERROR, TRY_AGAIN).into_response()
        }
    }
}

async fn build_export(m: &Modules, user: &CurrentUser) -> Result<Export, String> {
    let account = m
        .auth_web
        .service
        .account_record(user.id)
        .await
        .map_err(|e| e.to_string())?;
    let offices = m
        .teams
        .service()
        .offices_of(user.id)
        .await
        .map_err(|e| e.to_string())?;
    let listings = m
        .listings
        .list_all(user.id, &listings::Filter::default())
        .await
        .map_err(|e| e.to_string())?;
    let site = m.sites.own_site(user.id).await.map_err(|e| e.to_string())?;
    let notification_devices = m
        .push
        .devices(user.id)
        .await
        .map_err(|e| e.to_string())?
        .len();
    Ok(Export {
        exported_at: chrono::Utc::now(),
        notice: NOTICE,
        account,
        offices,
        listings,
        site,
        notification_devices,
    })
}
