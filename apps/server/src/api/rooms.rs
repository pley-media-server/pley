//! Watch Together's routes (docs/API.md, "Watch Together"): see
//! [`crate::rooms`]. Any user of this server joins a room with its code,
//! when they may play its title themselves. A room's members are players,
//! each its user's own: nobody reports, commands or leaves for another.

use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::Deserialize;

use super::items::{may_play, playable_or_404};
use crate::auth::AuthUser;
use crate::error::{ApiResult, AppError};
use crate::rooms::{Joiner, MAX_MEMBERS, MAX_ROOMS_EACH, Refused, Report, RoomCommand, RoomView};
use crate::state::AppState;

/// The furthest place a player names in a title whose length isn't known,
/// as a remote's `seek`: a day.
const MAX_POSITION_MS: i64 = 24 * 60 * 60 * 1000;
/// The longest id a player gives itself.
const MAX_CLIENT_ID: usize = 128;

fn refused(why: Refused) -> AppError {
    match why {
        Refused::Unknown => AppError::not_found("no such room"),
        Refused::Full => AppError::ConflictAs("room_full", format!("a room has {MAX_MEMBERS} members at most")),
        Refused::TooMany => {
            AppError::ConflictAs("too_many_rooms", format!("you are in {MAX_ROOMS_EACH} rooms already: leave one"))
        }
        Refused::NotHost => AppError::forbidden("only the room's host does that"),
        Refused::TooFast => AppError::TooManyRequests("too many commands at once: wait a moment".into()),
    }
}

fn read<T>(body: Result<Json<T>, JsonRejection>) -> ApiResult<T> {
    body.map(|Json(body)| body).map_err(|err| AppError::bad_request(err.body_text()))
}

/// That a place is somewhere in a title.
fn place(position_ms: i64) -> ApiResult<i64> {
    if (0..=MAX_POSITION_MS).contains(&position_ms) {
        return Ok(position_ms);
    }
    Err(AppError::bad_request(format!("position_ms must be between 0 and {MAX_POSITION_MS}")))
}

/// The caller on the player that calls itself `client_id`, by the name
/// people see.
async fn joiner(state: &AppState, user: &AuthUser, client_id: String) -> ApiResult<Joiner> {
    if client_id.is_empty() || client_id.len() > MAX_CLIENT_ID {
        return Err(AppError::bad_request(format!("client_id must have 1 to {MAX_CLIENT_ID} characters")));
    }
    let name: Option<String> = sqlx::query_scalar("SELECT display_name FROM users WHERE id = ?")
        .bind(user.id)
        .fetch_optional(&state.db.read)
        .await?
        .flatten();
    let name = name.filter(|name| !name.trim().is_empty()).unwrap_or_else(|| user.username.clone());
    Ok(Joiner { user_id: user.id, name, client_id })
}

#[derive(Deserialize)]
pub struct NewRoom {
    item_id: i64,
    client_id: String,
    #[serde(default)]
    position_ms: i64,
    #[serde(default = "playing")]
    playing: bool,
}

fn playing() -> bool {
    true
}

/// `POST /api/rooms`: a room for what the caller's player plays, with that
/// player as its host.
pub async fn create(
    State(state): State<AppState>,
    user: AuthUser,
    body: Result<Json<NewRoom>, JsonRejection>,
) -> ApiResult<Json<RoomView>> {
    let body = read(body)?;
    let position_ms = place(body.position_ms)?;
    let row = playable_or_404(&state, &user, body.item_id).await?;
    if !matches!(row.kind.as_str(), "movie" | "episode" | "extra") {
        return Err(AppError::bad_request("only movies, episodes and extras can be watched together"));
    }
    let who = joiner(&state, &user, body.client_id).await?;
    let duration_ms = row.duration_ms.unwrap_or(0);
    state.rooms.create(who, row.id, duration_ms, position_ms, body.playing).map(Json).map_err(refused)
}

#[derive(Deserialize)]
pub struct Join {
    client_id: String,
}

/// `POST /api/rooms/{code}/join`: a title the caller may not play answers
/// as a room that isn't there.
pub async fn join(
    State(state): State<AppState>,
    user: AuthUser,
    Path(code): Path<String>,
    body: Result<Json<Join>, JsonRejection>,
) -> ApiResult<Json<RoomView>> {
    let body = read(body)?;
    let item_id = state.rooms.item_of(&code).ok_or_else(|| refused(Refused::Unknown))?;
    if !may_play(&state, &user, item_id).await? {
        return Err(refused(Refused::Unknown));
    }
    let who = joiner(&state, &user, body.client_id).await?;
    state.rooms.join(&code, who).map(Json).map_err(refused)
}

/// `POST /api/rooms/{code}/members/{member}/report`: what a member's player
/// does, answered with where the room is.
pub async fn report(
    State(state): State<AppState>,
    user: AuthUser,
    Path((code, member)): Path<(String, String)>,
    body: Result<Json<Report>, JsonRejection>,
) -> ApiResult<Json<RoomView>> {
    let report = read(body)?;
    place(report.position_ms)?;
    // A library or a title taken from them since ends it for them.
    if let Some(item_id) = state.rooms.item_of(&code)
        && !may_play(&state, &user, item_id).await?
    {
        state.rooms.leave(&code, &member, user.id);
        return Err(refused(Refused::Unknown));
    }
    state.rooms.report(&code, &member, user.id, report).map(Json).map_err(refused)
}

#[derive(Deserialize)]
pub struct Command {
    command: RoomCommand,
    #[serde(default)]
    position_ms: Option<i64>,
}

/// `POST /api/rooms/{code}/members/{member}/command`: the host plays,
/// pauses or seeks for everyone.
pub async fn command(
    State(state): State<AppState>,
    user: AuthUser,
    Path((code, member)): Path<(String, String)>,
    body: Result<Json<Command>, JsonRejection>,
) -> ApiResult<Json<RoomView>> {
    let body = read(body)?;
    let position_ms = body.position_ms.map(place).transpose()?;
    if body.command == RoomCommand::Seek && position_ms.is_none() {
        return Err(AppError::bad_request("seek needs position_ms"));
    }
    state.rooms.command(&code, &member, user.id, body.command, position_ms).map(Json).map_err(refused)
}

/// `DELETE /api/rooms/{code}/members/{member}`: leaves; `204` also once gone.
pub async fn leave(
    State(state): State<AppState>,
    user: AuthUser,
    Path((code, member)): Path<(String, String)>,
) -> StatusCode {
    state.rooms.leave(&code, &member, user.id);
    StatusCode::NO_CONTENT
}
