//! JSON for the iOS and Android apps: which office the signed-in person
//! works in and who is in it. Inviting and removing happen on the web.

use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
    Extension, Json, Router,
};
use common::CurrentUser;
use serde_json::json;

use crate::TeamsService;

pub fn router(service: TeamsService) -> Router {
    Router::new()
        .route("/api/v1/team", get(team))
        .with_state(service)
}

async fn team(State(s): State<TeamsService>, Extension(user): Extension<CurrentUser>) -> Response {
    let loaded = async {
        let members = s.members(user.office).await?;
        let office_name = s.office_name(user.id).await?;
        Ok::<_, sqlx::Error>((members, office_name))
    }
    .await;
    match loaded {
        Ok((members, office_name)) => Json(json!({
            "office_id": user.office,
            "office_name": office_name,
            "role": user.role,
            "members": members,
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
