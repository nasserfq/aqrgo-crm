//! JSON for the iOS and Android apps: which office the signed-in person
//! works in, who is in it, their other offices and switching between them.
//! Inviting and removing happen on the web.

use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Extension, Json, Router,
};
use common::CurrentUser;
use serde_json::json;

use crate::TeamsService;

pub fn router(service: TeamsService) -> Router {
    Router::new()
        .route("/api/v1/team", get(team))
        .route("/api/v1/offices/{id}/switch", post(switch))
        .with_state(service)
}

/// Works in another office the person belongs to; `403` for any other.
async fn switch(
    State(s): State<TeamsService>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<i64>,
) -> Response {
    match s.switch(&user, id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(crate::TeamsError::NotMember) => (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": crate::TeamsError::NotMember.public_message() })),
        )
            .into_response(),
        Err(e) => {
            tracing::error!(error = %e, "office switch failed");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "حدث خطأ، حاول مرة أخرى" })),
            )
                .into_response()
        }
    }
}

async fn team(State(s): State<TeamsService>, Extension(user): Extension<CurrentUser>) -> Response {
    let loaded = async {
        let members = s.members(user.office).await?;
        let offices = s.offices_of(user.id).await?;
        Ok::<_, sqlx::Error>((members, offices))
    }
    .await;
    match loaded {
        Ok((members, offices)) => Json(json!({
            "office_id": user.office,
            "office_name": user.office_name,
            "role": user.role,
            "members": members,
            "offices": offices,
        }))
        .into_response(),
        Err(e) => {
            tracing::error!(error = %e, "team api failed");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "حدث خطأ، حاول مرة أخرى" })),
            )
                .into_response()
        }
    }
}
