//! Themed lists: playlists and collections of what fits a few words (see
//! `crate::themed`).

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use serde::{Deserialize, Serialize};

use crate::api::libraries::visible_library;
use crate::auth::{AdminUser, AuthUser};
use crate::error::{ApiResult, AppError};
use crate::events::ServerEvent;
use crate::library::LibraryKind;
use crate::mixes::Ai;
use crate::playlists::{self, Kind};
use crate::state::AppState;
use crate::themed::{self, DEFAULT_LENGTH, Keep, MAX_LENGTH, MAX_PROMPT_CHARS};

#[derive(Serialize)]
pub struct ThemedInfo {
    /// Whether an AI service chooses what fits (else Pley looks for the words).
    ai: bool,
    max_length: usize,
    max_prompt: usize,
}

/// `GET /api/themed`: what making a themed list offers.
pub async fn info(State(state): State<AppState>, _user: AuthUser) -> Json<ThemedInfo> {
    let ai = Ai::from_settings(&state.settings.get()).is_some();
    Json(ThemedInfo { ai, max_length: MAX_LENGTH, max_prompt: MAX_PROMPT_CHARS })
}

#[derive(Deserialize)]
pub struct NewPlaylist {
    library_id: i64,
    prompt: String,
    #[serde(default)]
    length: Option<usize>,
}

#[derive(Deserialize)]
pub struct NewCollection {
    prompt: String,
    #[serde(default)]
    length: Option<usize>,
}

#[derive(Serialize)]
pub struct MadeList {
    #[serde(skip_serializing_if = "Option::is_none")]
    playlist_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    collection_id: Option<i64>,
    title: String,
    item_count: usize,
    by_ai: bool,
}

/// The request's words and length, checked.
fn checked(prompt: &str, length: Option<usize>) -> ApiResult<(&str, usize)> {
    let prompt = prompt.trim();
    if prompt.is_empty() || prompt.chars().count() > MAX_PROMPT_CHARS {
        return Err(AppError::bad_request(format!("say what the list holds in 1 to {MAX_PROMPT_CHARS} characters")));
    }
    let length = length.unwrap_or(DEFAULT_LENGTH);
    if !(1..=MAX_LENGTH).contains(&length) {
        return Err(AppError::bad_request(format!("a list holds 1 to {MAX_LENGTH} items")));
    }
    Ok((prompt, length))
}

/// A list of `library_id` as `keep` says, for `user`.
async fn make(
    state: &AppState,
    user: &AuthUser,
    headers: &HeaderMap,
    library_id: i64,
    keep: Keep,
    prompt: &str,
    length: usize,
) -> ApiResult<themed::Made> {
    let library = visible_library(state, user, library_id).await?;
    let library_kind = library.kind();
    if !matches!(library_kind, LibraryKind::Movies | LibraryKind::Shows) {
        return Err(AppError::bad_request("themed lists are for movie and TV libraries"));
    }
    let settings = state.settings.get();
    let language = crate::i18n::for_user(&state.db, user.id, &settings.language, headers).await?;
    let ai = Ai::from_settings(&settings);
    let request = themed::Request { library_id, library_kind, keep, prompt, length, language };
    themed::make(&state.db, user, &request, ai.as_ref()).await
}

/// `POST /api/themed`: a playlist of a library's movies, or a TV library's
/// episodes, that fit the request, kept as one of the user's playlists.
pub async fn create_playlist(
    State(state): State<AppState>,
    user: AuthUser,
    headers: HeaderMap,
    Json(body): Json<NewPlaylist>,
) -> ApiResult<(StatusCode, Json<MadeList>)> {
    let (prompt, length) = checked(&body.prompt, body.length)?;
    let made = make(&state, &user, &headers, body.library_id, Keep::Playlist, prompt, length).await?;
    let id = playlists::create(&state.db, &user, &made.title, Kind::Video).await?;
    if let Err(err) = playlists::add(&state.db, &user, id, &made.item_ids).await {
        playlists::delete(&state.db, &user, id).await?;
        return Err(err);
    }
    let list = MadeList {
        playlist_id: Some(id),
        collection_id: None,
        title: made.title,
        item_count: made.item_ids.len(),
        by_ai: made.by_ai,
    };
    Ok((StatusCode::CREATED, Json(list)))
}

/// `POST /api/libraries/{id}/collections/themed`: a collection of the
/// library's movies or shows that fit the request, in the order chosen.
pub async fn create_collection(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    headers: HeaderMap,
    Path(library_id): Path<i64>,
    Json(body): Json<NewCollection>,
) -> ApiResult<(StatusCode, Json<MadeList>)> {
    let (prompt, length) = checked(&body.prompt, body.length)?;
    let made = make(&state, &admin, &headers, library_id, Keep::Collection, prompt, length).await?;
    let id = crate::collections::create(&state.db, library_id, &made.title, made.summary.as_deref()).await?;
    let added = crate::collections::add_items(&state.db, id, library_id, &made.item_ids).await?;
    crate::collections::reorder(&state.db, id, &made.item_ids).await?;
    state.events.send(ServerEvent::LibraryChanged { library_id });
    let list = MadeList {
        playlist_id: None,
        collection_id: Some(id),
        title: made.title,
        item_count: added as usize,
        by_ai: made.by_ai,
    };
    Ok((StatusCode::CREATED, Json(list)))
}
