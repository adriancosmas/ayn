//! ayn sync server.
//!
//! Env:
//! - `AYN_TOKEN` (required): bearer token every client must send.
//! - `AYN_ADDR`: listen address, default `127.0.0.1:7878`.
//! - `AYN_DB`: SQLite path, default `ayn.db`.

mod db;
mod linkfetch;

use std::net::SocketAddr;
use std::sync::Arc;

use anyhow::Context;
use axum::extract::{Query, Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use ayn_core::linkmeta::LinkMeta;
use ayn_core::sync::{PullResponse, PushRequest, PushResponse};
use serde::Deserialize;
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;

use crate::db::Db;
use crate::linkfetch::FetchError;

const MAX_PULL: u32 = 500;

#[derive(Clone)]
struct AppState {
    db: Db,
    token: Arc<str>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt().with_env_filter(env_filter()).init();

    let token = std::env::var("AYN_TOKEN").context("AYN_TOKEN must be set")?;
    anyhow::ensure!(token.len() >= 16, "AYN_TOKEN must be at least 16 characters");
    let addr: SocketAddr = std::env::var("AYN_ADDR")
        .unwrap_or_else(|_| "127.0.0.1:7878".into())
        .parse()
        .context("AYN_ADDR")?;
    let db = Db::open(std::env::var("AYN_DB").unwrap_or_else(|_| "ayn.db".into()))?;

    let app = router(AppState { db, token: token.into() });
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!("listening on {addr}");
    axum::serve(listener, app).await?;
    Ok(())
}

fn env_filter() -> tracing_subscriber::EnvFilter {
    tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "ayn_server=info,tower_http=info".into())
}

fn router(state: AppState) -> Router {
    let api = Router::new()
        .route("/sync/push", post(push))
        .route("/sync/pull", get(pull))
        .route("/linkmeta", get(linkmeta))
        .route_layer(middleware::from_fn_with_state(state.clone(), auth));

    Router::new()
        .route("/health", get(|| async { "ok" }))
        .nest("/api", api)
        // Clients authenticate with a bearer header, not cookies, so allowing
        // any origin does not expose a session to other sites.
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

async fn auth(State(s): State<AppState>, req: Request, next: Next) -> Response {
    let ok = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|t| constant_time_eq(t.as_bytes(), s.token.as_bytes()));
    if ok { next.run(req).await } else { StatusCode::UNAUTHORIZED.into_response() }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(serde_json::json!({ "error": self.1 }))).into_response()
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        tracing::error!("{e:#}");
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, "internal error".into())
    }
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> Result<T, ApiError> {
    Ok(tokio::task::spawn_blocking(f).await.map_err(anyhow::Error::from)??)
}

async fn push(State(s): State<AppState>, Json(req): Json<PushRequest>) -> Result<Json<PushResponse>, ApiError> {
    let accepted = blocking(move || s.db.push(&req.records)).await?;
    Ok(Json(PushResponse { accepted }))
}

#[derive(Deserialize)]
struct PullQuery {
    #[serde(default)]
    since: u64,
    limit: Option<u32>,
}

async fn pull(State(s): State<AppState>, Query(q): Query<PullQuery>) -> Result<Json<PullResponse>, ApiError> {
    let limit = q.limit.unwrap_or(MAX_PULL).clamp(1, MAX_PULL);
    Ok(Json(blocking(move || s.db.pull(q.since, limit)).await?))
}

#[derive(Deserialize)]
struct LinkQuery {
    url: String,
}

async fn linkmeta(Query(q): Query<LinkQuery>) -> Result<Json<LinkMeta>, ApiError> {
    linkfetch::fetch(&q.url).await.map(Json).map_err(|e| {
        let code = match e {
            FetchError::BadUrl | FetchError::BadScheme | FetchError::Blocked => StatusCode::BAD_REQUEST,
            _ => StatusCode::BAD_GATEWAY,
        };
        ApiError(code, e.to_string())
    })
}
