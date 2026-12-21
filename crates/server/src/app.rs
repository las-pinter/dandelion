//! Router construction.

use std::time::Duration;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Request},
    http::StatusCode,
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
};
use serde::Serialize;
use utoipa::ToSchema;

use crate::{
    agents, auth, containers, documents, health, metrics, openapi, processes, services,
    state::AppState, static_files, terminal, transcript, ws,
};

/// Error body returned by API routes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct ApiError {
    /// Stable machine-readable code.
    pub error: String,
    /// Human-readable detail.
    pub message: String,
}

/// Builds the application router with state applied and request checks on.
///
/// Mutating requests must come from the public origin, and protected routes
/// need a live session cookie. Add a domain router to `protected_routes`, not
/// `public_routes`: only health, `OpenAPI`, and the pre-session auth endpoints
/// are public.
pub fn build_router(state: AppState) -> Router {
    let origin_state = state.clone();
    let auth_state = state.clone();

    // Anyone can reach the pre-session routes, so they take small bodies and
    // a request that hangs there is cut off. Owner routes keep axum's 2 MiB
    // body limit (a pasted agent prompt can be large) and get no deadline (a
    // service restart can legitimately take a minute); `require_auth` turns
    // a caller without a session away before any body is read.
    let public = with_public_limits(public_routes());
    let protected = protected_routes().route_layer(middleware::from_fn_with_state(
        auth_state,
        auth::middleware::require_auth,
    ));
    let api =
        protected
            .merge(public)
            .fallback(api_not_found)
            .layer(middleware::from_fn_with_state(
                origin_state,
                auth::middleware::check_origin,
            ));

    Router::new()
        .nest("/api", api)
        .fallback(static_files::spa)
        .with_state(state)
}

/// Builds the router before state is applied; tests add routes to this.
///
/// This seam deliberately omits the auth and origin layers so a test can add
/// a handler and call it directly. `build_router` is what the binary serves;
/// never expose this one.
pub fn router_for_tests() -> Router<AppState> {
    let api = protected_routes()
        .merge(public_routes())
        .fallback(api_not_found);

    Router::new().nest("/api", api).fallback(static_files::spa)
}

fn public_routes() -> Router<AppState> {
    Router::new()
        .route("/health", get(health::health))
        .route("/openapi.json", get(openapi::openapi_json))
        .nest("/auth", auth::routes::public())
}

/// Every route that needs a session belongs here.
fn protected_routes() -> Router<AppState> {
    Router::new()
        .nest("/auth", auth::routes::protected())
        .nest("/system", metrics::routes::router())
        .nest("/processes", processes::router())
        .nest("/services", services::router())
        .nest("/containers", containers::router())
        .nest("/terminals", terminal::router())
        .nest("/agents", agents::router())
        .nest("/claude", transcript::router())
        .nest("/documents", documents::router())
        .route("/ws", get(ws::handler))
}

/// Largest pre-session request body. The biggest real one, a passkey
/// credential, is a few KiB.
const PUBLIC_BODY_BYTES: usize = 64 * 1024;

/// How long a pre-session request may take.
const PUBLIC_DEADLINE: Duration = Duration::from_secs(10);

/// The body limit and deadline every pre-session route gets.
fn with_public_limits<S>(routes: Router<S>) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    routes
        .route_layer(DefaultBodyLimit::max(PUBLIC_BODY_BYTES))
        .route_layer(middleware::from_fn(public_deadline))
}

/// Answers 408 when a public route does not finish within its deadline.
async fn public_deadline(request: Request, next: Next) -> Response {
    tokio::time::timeout(PUBLIC_DEADLINE, next.run(request))
        .await
        .unwrap_or_else(|_| {
            (
                StatusCode::REQUEST_TIMEOUT,
                Json(ApiError {
                    error: "timeout".to_owned(),
                    message: "the request took too long".to_owned(),
                }),
            )
                .into_response()
        })
}

// An axum handler must be async even when it has nothing to await.
#[allow(clippy::unused_async)]
async fn api_not_found() -> (StatusCode, Json<ApiError>) {
    (
        StatusCode::NOT_FOUND,
        Json(ApiError {
            error: "not_found".to_owned(),
            message: "no such API route".to_owned(),
        }),
    )
}

#[cfg(test)]
mod tests {
    use axum::{body::Body, http::Request, routing::get};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    use super::{PUBLIC_DEADLINE, Router, StatusCode, with_public_limits};

    async fn get_after(delay: std::time::Duration) -> (StatusCode, serde_json::Value) {
        let app = with_public_limits(Router::new().route(
            "/slow",
            get(move || async move {
                tokio::time::sleep(delay).await;
                "done"
            }),
        ));
        let response = app
            .oneshot(Request::get("/slow").body(Body::empty()).expect("request"))
            .await
            .expect("the router answers");
        let status = response.status();
        let bytes = response
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let body = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
        (status, body)
    }

    #[tokio::test(start_paused = true)]
    async fn a_public_request_past_its_deadline_answers_408() {
        let (status, body) = get_after(PUBLIC_DEADLINE * 2).await;

        assert_eq!(status, StatusCode::REQUEST_TIMEOUT);
        assert_eq!(body["error"], "timeout");
    }

    #[tokio::test(start_paused = true)]
    async fn a_public_request_inside_its_deadline_is_answered() {
        let (status, _) = get_after(PUBLIC_DEADLINE / 2).await;

        assert_eq!(status, StatusCode::OK);
    }
}
