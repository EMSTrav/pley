use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use serde::Serialize;

use super::items::item_or_404;
use super::libraries::{Hub, Hubs};
use super::{truthy, wants_summaries};
use crate::auth::AuthUser;
use crate::catalog::{self, ItemSummary};
use crate::error::{ApiResult, AppError};
use crate::i18n;
use crate::people::PersonSummary;
use crate::state::AppState;

pub async fn home(
    State(state): State<AppState>,
    user: AuthUser,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<Json<Hubs>> {
    let language = i18n::for_user(&state.db, user.id, &state.settings.get().language, &headers).await?;
    let summaries = wants_summaries(&query);
    // Every hub at the same time: they don't depend on each other.
    let (continue_rows, listening, my_list, rows) = tokio::try_join!(
        catalog::continue_watching(&state.db, user.id, None, 20),
        // Only for who gets audiobooks (`AuthUser::audiobooks`).
        async {
            if user.audiobooks() {
                catalog::continue_listening(&state.db, user.id, None, 20).await
            } else {
                Ok(Vec::new())
            }
        },
        catalog::watchlist(&state.db, user.id, Some(20)),
        // Then the rows administrators put on Home.
        crate::rows::home(&state.db, &user, language),
    )?;
    let mut hubs = vec![
        Hub {
            key: "continue_watching".into(),
            title: i18n::t(language, "hubs.continueWatching"),
            library_id: None,
            collection_ids: Vec::new(),
            items: continue_rows.iter().map(|r| r.to_summary_with(summaries)).collect(),
        },
        Hub {
            key: "continue_listening".into(),
            title: i18n::t(language, "hubs.continueListening"),
            library_id: None,
            collection_ids: Vec::new(),
            items: listening.iter().map(|r| r.to_summary_with(summaries)).collect(),
        },
        Hub {
            key: "my_list".into(),
            title: i18n::t(language, "hubs.myList"),
            library_id: None,
            collection_ids: Vec::new(),
            items: my_list.iter().map(|r| r.to_summary_with(summaries)).collect(),
        },
    ];
    hubs.extend(rows.into_iter().map(|row| Hub::of_row(row, summaries)));
    hubs.retain(|h| !h.items.is_empty());
    Ok(Json(Hubs { hubs }))
}

/// `DELETE /api/continue-watching/{id}`: takes a row out of the user's
/// Continue Watching (every one: Home's, the libraries', the Jellyfin API's) until
/// they play it again. An episode takes its whole show out. Progress and
/// watched marks stay as they are.
pub async fn hide_continue_watching(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    let row = item_or_404(&state, user.id, id).await?;
    let title = catalog::continue_watching_title(&row)
        .ok_or_else(|| AppError::bad_request("only movies and shows are in Continue Watching"))?;
    catalog::hide_from_continue_watching(&state.db, &state.events, user.id, title).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
pub struct SearchResults {
    items: Vec<ItemSummary>,
    /// With `about=1`, movies and shows by the words of their tagline,
    /// summary and title between them: what `items` has isn't here. Apps
    /// that don't show them don't ask, and don't wait for them.
    about: Vec<ItemSummary>,
    people: Vec<PersonSummary>,
    /// Live TV channels by name, number or what's on, for those it's open to.
    channels: Vec<crate::livetv::Channel>,
}

pub async fn search(
    State(state): State<AppState>,
    user: AuthUser,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<Json<SearchResults>> {
    let q = query.get("q").map(|s| s.trim()).unwrap_or_default();
    // Up to `limit` of each: titles, titles by their summary, people and channels.
    let limit = query.get("limit").and_then(|l| l.parse::<i64>().ok()).unwrap_or(40).clamp(1, 200);
    let about = query.get("about").is_some_and(|v| truthy(v));
    let titles = async {
        if about {
            crate::search::items_and_summaries(&state.db, user.id, q, limit).await
        } else {
            Ok((crate::search::items(&state.db, user.id, q, limit).await?, Vec::new()))
        }
    };
    // Titles and people at the same time.
    let ((mut rows, mut about), people, libraries) = tokio::try_join!(
        titles,
        crate::search::people(&state.db, user.id, q, limit),
        crate::access::library_ids(&state.db, &user)
    )?;
    // Titles of libraries the request doesn't get (an app's audiobooks).
    let gets = |r: &catalog::ItemRow| libraries.as_ref().is_none_or(|ids| ids.contains(&r.library_id));
    rows.retain(gets);
    about.retain(gets);
    let summaries = wants_summaries(&query);
    let channels = if !q.is_empty() && state.live.may_watch(&user).await {
        state.live.browse(&user, &crate::livetv::Category::All, q, 0, limit as usize, None).await?.channels
    } else {
        Vec::new()
    };
    let shown = |rows: Vec<catalog::ItemRow>| rows.iter().map(|r| r.to_summary_with(summaries)).collect();
    Ok(Json(SearchResults { items: shown(rows), about: shown(about), people, channels }))
}
