//! The team page (`/team`), invite links (`/join/<token>`) and the
//! middleware that puts each signed-in person in their office.

use askama::Template;
use axum::{
    extract::{Path, Request, State},
    http::StatusCode,
    middleware::Next,
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
    Extension, Form, Router,
};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use common::{ui::Nav, CurrentUser};
use serde::Deserialize;

use crate::{
    JoinError, Member, OfficeChoice, PendingInvite, TeamsError, TeamsService, INVITE_DAYS,
};

/// Holds an invite link's token while the person signs in.
const JOIN_COOKIE: &str = "aqrgo_join";

#[derive(Clone, Debug)]
pub struct TeamsWeb {
    service: TeamsService,
    secure_cookies: bool,
}

impl TeamsWeb {
    /// `public_url` is the CRM's own address; cookies are `Secure` on https.
    pub fn new(service: TeamsService, public_url: &str) -> Self {
        Self {
            service,
            secure_cookies: public_url.starts_with("https://"),
        }
    }

    pub fn service(&self) -> &TeamsService {
        &self.service
    }
}

/// Middleware, after sign-in: sets `CurrentUser::office` and `role` from the
/// person's membership. On the home page it also resumes an invite link
/// that was opened before signing in.
pub async fn place_in_office(
    State(state): State<TeamsWeb>,
    jar: CookieJar,
    mut req: Request,
    next: Next,
) -> Response {
    let Some(user) = req.extensions_mut().remove::<CurrentUser>() else {
        return next.run(req).await;
    };
    let placed = match state.service.place(user).await {
        Ok(u) => u,
        Err(e) => {
            tracing::error!(error = %e, "office lookup failed");
            return (StatusCode::INTERNAL_SERVER_ERROR, "حدث خطأ، حاول مرة أخرى").into_response();
        }
    };
    if req.method() == axum::http::Method::GET
        && req.uri().path() == "/"
        && jar.get(JOIN_COOKIE).is_some()
    {
        return Redirect::to("/team/join").into_response();
    }
    req.extensions_mut().insert(placed);
    next.run(req).await
}

/// The invite link from the email; works signed in or out.
pub fn public_router(state: TeamsWeb) -> Router {
    Router::new()
        .route("/join/{token}", get(open_invite))
        .with_state(state)
}

/// Pages behind sign-in (and [`place_in_office`]).
pub fn router(state: TeamsWeb) -> Router {
    Router::new()
        .route("/team", get(team_page))
        .route("/team/invite", post(invite))
        .route("/team/invites/{id}/cancel", post(cancel_invite))
        .route("/team/members/{id}/remove", post(remove_member))
        .route("/team/leave", post(leave))
        .route("/team/switch", post(switch))
        .route("/team/join", get(join_page).post(accept))
        .route("/team/join/decline", post(decline))
        .with_state(state)
}

fn page<T: Template>(t: &T) -> Response {
    match common::ui::render(t) {
        Ok(html) => Html(html).into_response(),
        Err(e) => {
            tracing::error!(error = %e);
            (StatusCode::INTERNAL_SERVER_ERROR, "خطأ في عرض الصفحة").into_response()
        }
    }
}

fn oops(e: impl std::fmt::Display) -> Response {
    tracing::error!(error = %e, "teams error");
    (StatusCode::INTERNAL_SERVER_ERROR, "حدث خطأ، حاول مرة أخرى").into_response()
}

#[derive(Template)]
#[template(path = "team.html")]
struct TeamPage {
    user: CurrentUser,
    nav: Nav,
    offices: Vec<OfficeChoice>,
    members: Vec<Member>,
    invites: Vec<PendingInvite>,
    invite_days: i32,
    flash: Option<String>,
    error: Option<String>,
}

impl TeamPage {
    /// The invite's last day, in Riyadh time.
    fn expires(&self, i: &PendingInvite) -> String {
        common::dates::full_ar_display((i.expires_at + chrono::Duration::hours(3)).date_naive())
    }
}

async fn render_team(
    s: &TeamsWeb,
    user: CurrentUser,
    flash: Option<String>,
    error: Option<String>,
) -> Response {
    let loaded = async {
        let members = s.service.members(user.office).await?;
        let invites = if user.is_owner() {
            s.service.pending_invites(user.office).await?
        } else {
            Vec::new()
        };
        let offices = s.service.offices_of(user.id).await?;
        Ok::<_, sqlx::Error>((members, invites, offices))
    }
    .await;
    match loaded {
        Ok((members, invites, offices)) => {
            let status = if error.is_some() {
                StatusCode::UNPROCESSABLE_ENTITY
            } else {
                StatusCode::OK
            };
            (
                status,
                page(&TeamPage {
                    user,
                    nav: Nav::Team,
                    offices,
                    members,
                    invites,
                    invite_days: INVITE_DAYS,
                    flash,
                    error,
                }),
            )
                .into_response()
        }
        Err(e) => oops(e),
    }
}

async fn team_page(State(s): State<TeamsWeb>, Extension(user): Extension<CurrentUser>) -> Response {
    render_team(&s, user, None, None).await
}

#[derive(Deserialize)]
struct InviteForm {
    email: String,
}

async fn invite(
    State(s): State<TeamsWeb>,
    Extension(user): Extension<CurrentUser>,
    Form(f): Form<InviteForm>,
) -> Response {
    match s.service.invite(&user, &f.email).await {
        Ok(()) => {
            let msg = format!("✓ أرسلنا الدعوة إلى {}", f.email.trim().to_lowercase());
            render_team(&s, user, Some(msg), None).await
        }
        Err(e) => {
            if matches!(e, TeamsError::Send(_) | TeamsError::Db(_)) {
                tracing::error!(error = %e, "invite failed");
            }
            render_team(&s, user, None, Some(e.public_message())).await
        }
    }
}

async fn cancel_invite(
    State(s): State<TeamsWeb>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<i64>,
) -> Response {
    match s.service.cancel_invite(&user, id).await {
        Ok(_) | Err(TeamsError::NotOwner) => Redirect::to("/team").into_response(),
        Err(e) => oops(e),
    }
}

async fn remove_member(
    State(s): State<TeamsWeb>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<i64>,
) -> Response {
    match s.service.remove(&user, id).await {
        Ok(_) | Err(TeamsError::NotOwner) => Redirect::to("/team").into_response(),
        Err(e) => oops(e),
    }
}

async fn leave(State(s): State<TeamsWeb>, Extension(user): Extension<CurrentUser>) -> Response {
    match s.service.leave(&user).await {
        Ok(()) => Redirect::to("/").into_response(),
        Err(TeamsError::OwnerCannotLeave) => Redirect::to("/team").into_response(),
        Err(e) => oops(e),
    }
}

#[derive(Deserialize)]
struct SwitchForm {
    office: i64,
}

/// Works in another of the person's offices. The choice is checked against
/// their memberships; anything else is refused.
async fn switch(
    State(s): State<TeamsWeb>,
    Extension(user): Extension<CurrentUser>,
    Form(f): Form<SwitchForm>,
) -> Response {
    match s.service.switch(&user, f.office).await {
        Ok(()) => Redirect::to("/").into_response(),
        Err(TeamsError::NotMember) => {
            (StatusCode::FORBIDDEN, "لست عضواً في هذا المكتب").into_response()
        }
        Err(e) => oops(e),
    }
}

fn join_cookie(s: &TeamsWeb, token: String) -> Cookie<'static> {
    Cookie::build((JOIN_COOKIE, token))
        .path("/")
        .http_only(true)
        .secure(s.secure_cookies)
        .same_site(SameSite::Lax)
        .max_age(time::Duration::days(1))
        .build()
}

fn without_join_cookie(jar: CookieJar) -> CookieJar {
    jar.remove(Cookie::build(JOIN_COOKIE).path("/").build())
}

/// Keeps the token in a cookie (out of the address bar and history) and
/// opens the invite, after sign-in if needed.
async fn open_invite(
    State(s): State<TeamsWeb>,
    jar: CookieJar,
    Path(token): Path<String>,
) -> Response {
    if token.len() > 128 || !token.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Redirect::to("/").into_response();
    }
    let cookie = join_cookie(&s, token);
    (jar.add(cookie), Redirect::to("/team/join")).into_response()
}

#[derive(Template)]
#[template(path = "join.html")]
struct JoinPage {
    user: CurrentUser,
    nav: Nav,
    invite: Option<crate::Invite>,
    error: Option<String>,
}

async fn join_page(
    State(s): State<TeamsWeb>,
    Extension(user): Extension<CurrentUser>,
    jar: CookieJar,
) -> Response {
    let Some(token) = jar.get(JOIN_COOKIE).map(|c| c.value().to_string()) else {
        return Redirect::to("/team").into_response();
    };
    match s.service.invite_for(&token).await {
        Ok(Some(invite)) => page(&JoinPage {
            user,
            nav: Nav::Team,
            invite: Some(invite),
            error: None,
        }),
        Ok(None) => (
            without_join_cookie(jar),
            page(&JoinPage {
                user,
                nav: Nav::Team,
                invite: None,
                error: Some(JoinError::InvalidInvite.public_message().into()),
            }),
        )
            .into_response(),
        Err(e) => oops(e),
    }
}

async fn accept(
    State(s): State<TeamsWeb>,
    Extension(user): Extension<CurrentUser>,
    jar: CookieJar,
) -> Response {
    let Some(token) = jar.get(JOIN_COOKIE).map(|c| c.value().to_string()) else {
        return Redirect::to("/team").into_response();
    };
    match s.service.accept(&user, &token).await {
        Ok(()) => (without_join_cookie(jar), Redirect::to("/")).into_response(),
        Err(JoinError::Db(e)) => oops(e),
        Err(e) => {
            let invite = s.service.invite_for(&token).await.ok().flatten();
            let jar = if invite.is_some() {
                jar
            } else {
                without_join_cookie(jar)
            };
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                jar,
                page(&JoinPage {
                    user,
                    nav: Nav::Team,
                    invite,
                    error: Some(e.public_message().into()),
                }),
            )
                .into_response()
        }
    }
}

async fn decline(jar: CookieJar) -> Response {
    (without_join_cookie(jar), Redirect::to("/")).into_response()
}
