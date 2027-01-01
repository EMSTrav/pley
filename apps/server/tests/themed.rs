//! Themed lists (docs/API.md: Themed lists): a library's movies or episodes
//! that fit a few words, found by Pley or chosen by a stand-in for an
//! OpenAI-compatible AI service, kept as playlists or collections.

mod common;

use std::collections::HashMap;
use std::sync::Arc;

use axum::Router;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use parking_lot::Mutex;
use serde_json::{Value, json};

use common::TestApp;

/// What the stand-in AI service was asked: the Authorization it got, and the body.
type Asked = Arc<Mutex<Vec<(Option<String>, Value)>>>;

/// The stand-in AI service. Asked what fits, it names Elf, the third
/// episode of `show` and one it wasn't given, and looks for "christmas";
/// asked to choose, it takes every item listed, last first, and one it
/// wasn't given.
async fn ai_service(fail: bool, show: i64) -> (Asked, String) {
    let asked: Asked = Arc::default();
    let seen = asked.clone();
    let app = Router::new().route(
        "/v1/chat/completions",
        post(move |headers: HeaderMap, axum::Json(body): axum::Json<Value>| {
            let seen = seen.clone();
            async move {
                let auth = headers.get("authorization").and_then(|v| v.to_str().ok()).map(str::to_owned);
                seen.lock().push((auth, body.clone()));
                if fail {
                    return (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        axum::Json(json!({"error": {"message": "overloaded"}})),
                    );
                }
                let prompt = body["messages"][1]["content"].as_str().unwrap_or_default();
                let numbered = |line: &str| line.split(" | ").next()?.trim().parse::<i64>().ok();
                let content = if prompt.contains("\"keywords\"") {
                    let mut named: Vec<i64> =
                        prompt.lines().filter(|l| l.contains("| Elf |")).filter_map(numbered).collect();
                    named.push(999_999);
                    json!({"title": "Holly Jolly", "keywords": ["Christmas"], "items": named,
                           "episodes": [[show, 1, 3], [999_999, 1, 1]]})
                } else {
                    let mut ids: Vec<i64> = prompt.lines().filter_map(numbered).collect();
                    ids.reverse();
                    ids.push(999_999);
                    json!({"title": "Snow Days", "summary": "Films for a  snowy night.", "items": ids})
                };
                (
                    StatusCode::OK,
                    axum::Json(
                        json!({"choices": [{"message": {"role": "assistant", "content": content.to_string()}}]}),
                    ),
                )
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (asked, format!("http://{addr}/v1"))
}

struct World {
    app: TestApp,
    admin: String,
    movies: i64,
    tv: i64,
    /// Movies and shows by title, episodes as "Show SxEy".
    ids: HashMap<String, i64>,
}

/// Three films, two of them about Christmas, and two shows with a
/// Christmas episode each (Taxi's second; Cheers's first, and the show).
async fn world() -> World {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    for name in ["Elf (2003)", "Home Alone (1990)", "Heat (1995)"] {
        app.media_file(&format!("movies/{name}.mkv"), 1024);
    }
    for e in 1..=3 {
        app.media_file(&format!("tv/Taxi (1978)/Season 01/Taxi - S01E0{e}.mkv"), 1024);
    }
    for e in 1..=2 {
        app.media_file(&format!("tv/Cheers (1982)/Season 01/Cheers - S01E0{e}.mkv"), 1024);
    }
    let movies = app.library(&admin, "Movies", "movies", "movies").await;
    let tv = app.library(&admin, "TV", "shows", "tv").await;
    let mut ids = app.ids(movies, &admin).await;
    ids.extend(app.ids(tv, &admin).await);
    let episodes: Vec<(i64, String, i64)> = sqlx::query_as(
        "SELECT e.id, s.title, e.idx FROM items e JOIN items s ON s.id = e.grandparent_id WHERE e.kind = 'episode'",
    )
    .fetch_all(&app.state.db.read)
    .await
    .unwrap();
    for (id, show, n) in episodes {
        ids.insert(format!("{show} S1E{n}"), id);
    }
    for (key, summary) in [
        ("Elf", "Buddy, raised by elves at the North Pole, looks for his father."),
        ("Home Alone", "A boy left behind at Christmas defends his house."),
        ("Heat", "A detective hunts a crew of thieves in Los Angeles."),
        ("Taxi S1E1", "Alex drives all night."),
        ("Taxi S1E2", "The garage throws a Christmas party."),
        ("Taxi S1E3", "Snow strands the drivers."),
        ("Cheers S1E1", "Christmas Eve at the bar."),
        ("Cheers S1E2", "Sam bets on a game."),
        ("Cheers", "A Boston bar, and its Christmas specials."),
    ] {
        sqlx::query("UPDATE items SET summary = ? WHERE id = ?")
            .bind(summary)
            .bind(ids[key])
            .execute(&app.state.db.write)
            .await
            .unwrap();
    }
    World { app, admin, movies, tv, ids }
}

/// The ids of a playlist's entries, in order.
async fn entries(w: &World, token: &str, made: &Value) -> Vec<i64> {
    let detail = w.app.get(&format!("/api/playlists/{}", made["playlist_id"]), token).await;
    assert_eq!(detail.status, StatusCode::OK, "{:?}", detail.body);
    detail.body["entries"].as_array().unwrap().iter().map(|e| e["item"]["id"].as_i64().unwrap()).collect()
}

#[tokio::test]
async fn pley_finds_what_holds_the_words_without_ai() {
    let w = world().await;
    let info = w.app.get("/api/themed", &w.admin).await;
    assert_eq!(info.body["ai"], false, "{:?}", info.body);

    let made = w.app.post("/api/themed", &w.admin, json!({"library_id": w.movies, "prompt": "christmas movies"})).await;
    assert_eq!(made.status, StatusCode::CREATED, "{:?}", made.body);
    assert_eq!((made.body["title"].as_str(), made.body["by_ai"].as_bool()), (Some("Christmas movies"), Some(false)));
    assert_eq!(entries(&w, &w.admin, &made.body).await, [w.ids["Home Alone"]]);
    let playlists = w.app.get("/api/playlists", &w.admin).await;
    assert_eq!(playlists.body["playlists"][0]["kind"], "video", "kept as a video playlist");

    // A TV library's episodes, one show's after another's.
    let made = w.app.post("/api/themed", &w.admin, json!({"library_id": w.tv, "prompt": "Christmas episodes"})).await;
    assert_eq!(made.status, StatusCode::CREATED, "{:?}", made.body);
    let got = entries(&w, &w.admin, &made.body).await;
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(got.contains(&w.ids["Taxi S1E2"]) && got.contains(&w.ids["Cheers S1E1"]), "{got:?}");

    // What can't make one.
    let music = w.app.library(&w.admin, "Music", "music", "music").await;
    for (body, status) in [
        (json!({"library_id": w.movies, "prompt": "  "}), StatusCode::BAD_REQUEST),
        (json!({"library_id": w.movies, "prompt": "x".repeat(201)}), StatusCode::BAD_REQUEST),
        (json!({"library_id": w.movies, "prompt": "christmas", "length": 0}), StatusCode::BAD_REQUEST),
        (json!({"library_id": w.movies, "prompt": "christmas", "length": 101}), StatusCode::BAD_REQUEST),
        (json!({"library_id": w.movies, "prompt": "Easter"}), StatusCode::BAD_REQUEST),
        (json!({"library_id": music, "prompt": "christmas"}), StatusCode::BAD_REQUEST),
        (json!({"library_id": 987_654, "prompt": "christmas"}), StatusCode::NOT_FOUND),
    ] {
        let refused = w.app.post("/api/themed", &w.admin, body.clone()).await;
        assert_eq!(refused.status, status, "{body}: {:?}", refused.body);
    }
    // Nor from a library someone may not open.
    let (kid, _) = w.app.user(&w.admin, "kid", json!({"all_libraries": false, "library_ids": []})).await;
    let theirs = w.app.post("/api/themed", &kid, json!({"library_id": w.movies, "prompt": "christmas"})).await;
    assert_eq!(theirs.status, StatusCode::NOT_FOUND, "{:?}", theirs.body);
}

#[tokio::test]
async fn administrators_keep_a_themed_list_as_a_collection() {
    let w = world().await;
    let path = format!("/api/libraries/{}/collections/themed", w.tv);
    let made = w.app.post(&path, &w.admin, json!({"prompt": "Christmas", "length": 10})).await;
    assert_eq!(made.status, StatusCode::CREATED, "{:?}", made.body);
    assert_eq!(made.body["item_count"], 1, "{:?}", made.body);
    let collection = w.app.get(&format!("/api/collections/{}", made.body["collection_id"]), &w.admin).await;
    assert_eq!(collection.body["title"], "Christmas");
    let items: Vec<i64> =
        collection.body["items"].as_array().unwrap().iter().map(|i| i["id"].as_i64().unwrap()).collect();
    assert_eq!(items, [w.ids["Cheers"]], "a TV library's collection holds shows");

    let (bob, _) = w.app.user(&w.admin, "bob", json!({})).await;
    let refused = w.app.post(&path, &bob, json!({"prompt": "Christmas"})).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{:?}", refused.body);
}

#[tokio::test]
async fn an_ai_service_chooses_from_what_it_names_and_what_holds_its_words() {
    let w = world().await;
    let (asked, endpoint) = ai_service(false, w.ids["Taxi"]).await;
    let settings = json!({"ai_mixes": true, "ai_endpoint": endpoint, "ai_model": "test-model", "ai_api_key": "ai-key"});
    assert_eq!(w.app.put("/api/settings", &w.admin, settings).await.status, StatusCode::OK);
    assert_eq!(w.app.get("/api/themed", &w.admin).await.body["ai"], true);

    let made =
        w.app.post("/api/themed", &w.admin, json!({"library_id": w.movies, "prompt": "Films for \"Christmas\""})).await;
    assert_eq!(made.status, StatusCode::CREATED, "{:?}", made.body);
    assert_eq!((made.body["title"].as_str(), made.body["by_ai"].as_bool()), (Some("Snow Days"), Some(true)));
    assert_eq!(
        entries(&w, &w.admin, &made.body).await,
        [w.ids["Home Alone"], w.ids["Elf"]],
        "what it named and what holds its words, in its order, without the one it made up"
    );
    let calls = asked.lock().clone();
    assert_eq!(calls.len(), 2);
    let (auth, first) = &calls[0];
    assert_eq!(auth.as_deref(), Some("Bearer ai-key"));
    let scouting = first["messages"][1]["content"].as_str().unwrap();
    assert!(scouting.contains("\"Films for 'Christmas'\"") && scouting.contains("| Heat | 1995"), "{scouting}");
    let choosing = calls[1].1["messages"][1]["content"].as_str().unwrap();
    assert!(choosing.contains("left behind at Christmas") && !choosing.contains("Heat"), "{choosing}");
    for (_, body) in &calls {
        let said = body.to_string();
        assert!(!said.contains(".mkv") && !said.contains("movies/"), "no file is named: {said}");
    }

    // Episodes it knows of, with those that hold its words.
    let made = w.app.post("/api/themed", &w.admin, json!({"library_id": w.tv, "prompt": "Christmas episodes"})).await;
    let got = entries(&w, &w.admin, &made.body).await;
    let mut want = vec![w.ids["Taxi S1E3"], w.ids["Taxi S1E2"], w.ids["Cheers S1E1"]];
    want.sort();
    let mut sorted = got.clone();
    sorted.sort();
    assert_eq!(sorted, want, "{got:?}");

    // A collection keeps the line saying what it holds.
    let path = format!("/api/libraries/{}/collections/themed", w.movies);
    let made = w.app.post(&path, &w.admin, json!({"prompt": "Christmas"})).await;
    assert_eq!(made.status, StatusCode::CREATED, "{:?}", made.body);
    let collection = w.app.get(&format!("/api/collections/{}", made.body["collection_id"]), &w.admin).await;
    assert_eq!(collection.body["summary"], "Films for a snowy night.");
    let titles: Vec<&str> =
        collection.body["items"].as_array().unwrap().iter().map(|i| i["title"].as_str().unwrap()).collect();
    assert_eq!(titles, ["Home Alone", "Elf"], "in the order chosen");
}

#[tokio::test]
async fn pley_makes_the_list_when_the_ai_service_fails() {
    let w = world().await;
    let (asked, endpoint) = ai_service(true, w.ids["Taxi"]).await;
    let settings = json!({"ai_mixes": true, "ai_endpoint": endpoint, "ai_model": "test-model"});
    assert_eq!(w.app.put("/api/settings", &w.admin, settings).await.status, StatusCode::OK);

    let made = w.app.post("/api/themed", &w.admin, json!({"library_id": w.movies, "prompt": "christmas"})).await;
    assert_eq!(made.status, StatusCode::CREATED, "{:?}", made.body);
    assert_eq!((made.body["title"].as_str(), made.body["by_ai"].as_bool()), (Some("Christmas"), Some(false)));
    assert_eq!(entries(&w, &w.admin, &made.body).await, [w.ids["Home Alone"]]);
    assert_eq!(asked.lock().len(), 1, "not asked again once it failed");
}
