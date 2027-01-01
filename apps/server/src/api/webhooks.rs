//! Settings → Webhooks (docs/API.md, "Webhooks"): administrators only, from
//! the web app; no app's token reaches these routes, which hold keys.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::Serialize;

use crate::auth::AdminUser;
use crate::error::{ApiResult, AppError};
use crate::state::AppState;
use crate::webhooks::{
    Created, DeliveryView, Draft, Example, ExampleRequest, MAX_WEBHOOKS, Patch, TestRequest, TestResult, Updated,
    WebhookView,
};

/// The largest body these routes take: a webhook's fields, its headers and
/// limits included.
pub const BODY_MAX: usize = 64 * 1024;

/// Does `change` to its end even when whoever asked for it leaves: what is
/// sent to webhooks follows each change once it is saved.
async fn to_its_end<T: Send + 'static>(
    change: impl Future<Output = Result<T, AppError>> + Send + 'static,
) -> ApiResult<T> {
    tokio::spawn(change).await.map_err(|err| AppError::Internal(err.into()))?
}

#[derive(Serialize)]
pub struct Listed {
    webhooks: Vec<WebhookView>,
    /// Webhooks can be added and sent: the server can use its `secret.key`.
    available: bool,
    max: usize,
}

/// `GET /api/webhooks`.
pub async fn list(State(state): State<AppState>, _admin: AdminUser) -> ApiResult<Json<Listed>> {
    Ok(Json(Listed {
        webhooks: state.webhooks.list().await?,
        available: state.webhooks.available(),
        max: MAX_WEBHOOKS,
    }))
}

/// `POST /api/webhooks`: the new webhook, with its signing secret this once.
pub async fn create(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(draft): Json<Draft>,
) -> ApiResult<(StatusCode, Json<Created>)> {
    let created = to_its_end(async move { state.webhooks.create(draft, &admin.username).await }).await?;
    Ok((StatusCode::CREATED, Json(created)))
}

/// `PATCH /api/webhooks/{id}`: with a new `secret`, this once, when the
/// saved one couldn't be read and the address was typed again.
pub async fn update(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<i64>,
    Json(patch): Json<Patch>,
) -> ApiResult<Json<Updated>> {
    Ok(Json(to_its_end(async move { state.webhooks.update(id, patch, &admin.username).await }).await?))
}

/// `DELETE /api/webhooks/{id}`.
pub async fn delete(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    to_its_end(async move { state.webhooks.delete(id, &admin.username).await }).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /api/webhooks/{id}/secret`: a new signing secret, this once.
pub async fn rotate_secret(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Created>> {
    Ok(Json(state.webhooks.rotate_secret(id, &admin.username).await?))
}

/// `POST /api/webhooks/{id}/test`.
pub async fn test(
    State(state): State<AppState>,
    _admin: AdminUser,
    Path(id): Path<i64>,
    Json(req): Json<TestRequest>,
) -> ApiResult<Json<TestResult>> {
    Ok(Json(state.webhooks.test_saved(id, req).await?))
}

/// `POST /api/webhooks/test`: a test to an address not saved yet.
pub async fn test_draft(
    State(state): State<AppState>,
    _admin: AdminUser,
    Json(req): Json<TestRequest>,
) -> ApiResult<Json<TestResult>> {
    Ok(Json(state.webhooks.test_draft(req).await?))
}

/// `GET /api/webhooks/example`: what a webhook would send, made up.
pub async fn example(
    State(state): State<AppState>,
    _admin: AdminUser,
    Query(req): Query<ExampleRequest>,
) -> ApiResult<Json<Example>> {
    Ok(Json(state.webhooks.example(&req)?))
}

/// `GET /api/webhooks/{id}/deliveries`.
pub async fn deliveries(
    State(state): State<AppState>,
    _admin: AdminUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Vec<DeliveryView>>> {
    Ok(Json(state.webhooks.deliveries(id).await?))
}

/// `POST /api/webhooks/{id}/deliveries/{delivery}/retry`: a failed delivery
/// sent again.
pub async fn redeliver(
    State(state): State<AppState>,
    _admin: AdminUser,
    Path((id, delivery)): Path<(i64, i64)>,
) -> ApiResult<StatusCode> {
    state.webhooks.redeliver(id, delivery).await?;
    Ok(StatusCode::ACCEPTED)
}
