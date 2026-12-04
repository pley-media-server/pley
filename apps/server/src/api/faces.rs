//! "In this scene" ([`crate::faces`]): a film's scan with the cast members
//! it found, and scans administrators ask for.

use std::collections::HashSet;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::Serialize;

use super::items::item_or_404;
use crate::auth::{AdminUser, AuthUser};
use crate::catalog;
use crate::error::{ApiResult, AppError};
use crate::faces::{Job, Span};
use crate::people::{self, Role};
use crate::state::AppState;

#[derive(Debug, Serialize)]
pub struct Faces {
    /// Whether this server can scan faces.
    available: bool,
    /// When the film was scanned (Unix seconds), if it was.
    #[serde(skip_serializing_if = "Option::is_none")]
    scanned_at: Option<i64>,
    /// A scan waiting, under way or failed: for administrators.
    #[serde(skip_serializing_if = "Option::is_none")]
    job: Option<Job>,
    /// The cast members found, in billing order.
    people: Vec<Person>,
    /// When each is on screen, in order of start.
    spans: Vec<Span>,
}

#[derive(Debug, Serialize)]
struct Person {
    id: i64,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    character: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    photo_url: Option<String>,
}

/// `GET /api/items/{id}/faces`: who is on screen when, for a film someone
/// can see. Only the film's current cast is named: a credit removed since
/// the scan takes its spans with it.
pub async fn get(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>) -> ApiResult<Json<Faces>> {
    let row = item_or_404(&state, user.id, id).await?;
    let mut out = Faces {
        available: state.faces.available(),
        scanned_at: None,
        job: None,
        people: Vec::new(),
        spans: Vec::new(),
    };
    if row.kind != "movie" {
        return Ok(Json(out));
    }
    if user.is_admin {
        out.job = state.faces.job(id);
    }
    let fingerprint = catalog::files_for_item(&state.db, id).await?.into_iter().next().and_then(|f| f.fingerprint);
    let Some(timeline) = (match fingerprint {
        Some(fingerprint) => state.faces.timeline(&fingerprint).await,
        None => None,
    }) else {
        return Ok(Json(out));
    };
    let cast: Vec<people::Credit> =
        people::for_item(&state.db, id).await?.into_iter().filter(|c| c.role == Role::Actor).collect();
    let credited: HashSet<i64> = cast.iter().map(|c| c.id).collect();
    out.spans = timeline.spans.into_iter().filter(|s| credited.contains(&s.person_id)).collect();
    let mut named: HashSet<i64> = out.spans.iter().map(|s| s.person_id).collect();
    // An actor credited twice (two parts) is named once, by the first.
    out.people = cast
        .into_iter()
        .filter(|c| named.remove(&c.id))
        .map(|c| Person { id: c.id, name: c.name, character: c.character, photo_url: c.photo_url })
        .collect();
    out.scanned_at = Some(timeline.scanned_at);
    Ok(Json(out))
}

/// `POST /api/items/{id}/faces/scan`: puts a film in line to be scanned,
/// again if it was.
pub async fn scan(
    State(state): State<AppState>,
    AdminUser(user): AdminUser,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    let row = item_or_404(&state, user.id, id).await?;
    if !state.faces.available() {
        return Err(AppError::bad_request("this build of Pley can't scan faces"));
    }
    if row.kind != "movie" {
        return Err(AppError::bad_request("only movies are scanned for faces"));
    }
    state.faces.queue(id);
    Ok(StatusCode::ACCEPTED)
}
