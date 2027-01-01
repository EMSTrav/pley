//! Themed lists: movies or episodes of one library that fit a few words
//! ("Christmas movies", "Halloween episodes"), kept as one of the user's
//! playlists, or, for an administrator, as a collection of the library's
//! movies or shows that everyone sees.
//!
//! With an AI service set up ([`crate::mixes::Ai`]), it's asked twice. First
//! it reads the request and the library's titles, and answers with the
//! titles it knows fit, episodes of the listed shows it knows fit, and words
//! to look for. Pley then finds the titles and episodes whose names,
//! taglines, genres or summaries hold those words, and the service picks,
//! orders and names the list from them, with a line saying what it holds.
//! Without a service, or when it fails, Pley looks for the request's own
//! words and lists what holds the most of them.
//!
//! The service is sent the request's words, the language, the library's
//! titles and years, and the candidates' names, years, genres, taglines and
//! the start of their summaries: never files, accounts or anything else. It
//! answers with ids from what it was sent, so a list holds only what the
//! user may see.

use std::collections::HashSet;

use anyhow::anyhow;

use crate::auth::AuthUser;
use crate::catalog::{ME_CTE, VISIBLE};
use crate::db::Db;
use crate::error::AppError;
use crate::library::LibraryKind;
use crate::mixes::{Ai, json_in, language_name};

/// Items in a list: the default and the most.
pub const DEFAULT_LENGTH: usize = 25;
pub const MAX_LENGTH: usize = 100;
/// The most of the request's own words.
pub const MAX_PROMPT_CHARS: usize = 200;
/// Titles of the library sent to the AI service, at most (the most recently
/// added when there are more).
const MAX_TITLES: i64 = 2_000;
/// Words to look for, and titles or episodes the AI service may name, at most.
const MAX_WORDS: usize = 30;
const MAX_NAMED: usize = 150;
/// Items matching the words that are looked at, and candidates the AI
/// service chooses from, at most.
const MAX_MATCHES: i64 = 3_000;
const MAX_CANDIDATES: usize = 150;
/// The most of a summary the AI service is sent.
const SUMMARY_CHARS: usize = 160;

/// Where a list goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    /// The user's own playlist: movies of a movie library, episodes of a TV one.
    Playlist,
    /// A collection of the library: its movies, or its shows.
    Collection,
}

/// What a list is made of: the kind of item it holds.
fn kind_of(library: LibraryKind, keep: Keep) -> Option<&'static str> {
    match (library, keep) {
        (LibraryKind::Movies, _) => Some("movie"),
        (LibraryKind::Shows, Keep::Playlist) => Some("episode"),
        (LibraryKind::Shows, Keep::Collection) => Some("show"),
        _ => None,
    }
}

/// What a list is made from.
pub struct Request<'a> {
    pub library_id: i64,
    pub library_kind: LibraryKind,
    pub keep: Keep,
    /// Their own words: what the list holds.
    pub prompt: &'a str,
    pub length: usize,
    /// The language to name it in (as [`crate::i18n`] has them).
    pub language: &'static str,
}

/// A list made: its name, a line saying what it holds (from the AI
/// service), and its items, in order.
#[derive(Debug, PartialEq)]
pub struct Made {
    pub title: String,
    pub summary: Option<String>,
    pub item_ids: Vec<i64>,
    /// Whether the AI service chose them.
    pub by_ai: bool,
}

/// A movie, show or episode a list may hold.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct Candidate {
    pub id: i64,
    pub title: String,
    pub year: Option<i64>,
    pub summary: Option<String>,
    pub tagline: Option<String>,
    /// A JSON array, as items keep them.
    pub genres: Option<String>,
    /// An episode's show, and its season and episode numbers.
    pub show_id: Option<i64>,
    pub show: Option<String>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
}

impl Candidate {
    fn genre_list(&self) -> Vec<String> {
        self.genres.as_deref().and_then(|g| serde_json::from_str(g).ok()).unwrap_or_default()
    }
}

/// The columns of a [`Candidate`], from `items i` with its parent `p` and
/// grandparent `gp` (which [`VISIBLE`] reads too).
const CANDIDATE: &str = "SELECT i.id, i.title, i.year, i.summary, i.tagline, i.genres, gp.id AS show_id,
        gp.title AS show, p.idx AS season, i.idx AS episode
     FROM items i LEFT JOIN items p ON p.id = i.parent_id LEFT JOIN items gp ON gp.id = i.grandparent_id";

/// Make a list for `user` from `request`, with `ai` when there is one. The
/// library must be a movie or TV library the user may open (the caller
/// checks), and a collection is an administrator's to make.
pub async fn make(db: &Db, user: &AuthUser, request: &Request<'_>, ai: Option<&Ai>) -> Result<Made, AppError> {
    let kind = kind_of(request.library_kind, request.keep)
        .ok_or_else(|| AppError::bad_request("themed lists are for movie and TV libraries"))?;
    let length = request.length.clamp(1, MAX_LENGTH);
    let prompt: String = request.prompt.trim().chars().take(MAX_PROMPT_CHARS).collect();
    let fallback_title = || title_from_prompt(&prompt);

    // What the AI service knows fits, and the words to look for.
    let mut scouted = None;
    if let Some(ai) = ai {
        match scout(db, user, request, kind, &prompt, ai).await {
            Ok(found) => scouted = Some(found),
            Err(err) => tracing::warn!("the AI service couldn't read the request; Pley looks for its words: {err:#}"),
        }
    }
    let words = match &scouted {
        Some(s) if !s.words.is_empty() => s.words.clone(),
        _ => words_of(&prompt),
    };
    let named = match &scouted {
        Some(s) => named(db, user, request.library_id, kind, s).await?,
        None => Vec::new(),
    };
    let matched = matching(db, user, request.library_id, kind, &words).await?;
    let candidates = merge(named, matched, MAX_CANDIDATES);
    if candidates.is_empty() {
        return Err(AppError::bad_request("nothing in this library fits those words"));
    }

    if let (Some(ai), Some(scouted)) = (ai, &scouted) {
        let (system, asked) = choose_prompt(&prompt, kind, &candidates, length, request.language);
        match ai.chat(&system, &asked).await {
            Ok(said) => match read_choice(&said, &candidates, length) {
                Some(choice) => {
                    let title = choice.title.or_else(|| scouted.title.clone()).unwrap_or_else(fallback_title);
                    return Ok(Made { title, summary: choice.summary, item_ids: choice.items, by_ai: true });
                }
                None => tracing::warn!("the AI service's list wasn't usable; Pley makes it instead"),
            },
            Err(err) => tracing::warn!("the AI service couldn't choose the list, Pley makes it instead: {err:#}"),
        }
    }
    let title = scouted.and_then(|s| s.title).unwrap_or_else(fallback_title);
    let item_ids = spread(&candidates, length);
    Ok(Made { title, summary: None, item_ids, by_ai: false })
}

/// What the AI service said of a request before seeing the candidates.
#[derive(Debug, Default, PartialEq)]
pub struct Scouted {
    pub title: Option<String>,
    /// Words to look for, lowercase.
    pub words: Vec<String>,
    /// Movies or shows of the library it knows fit.
    pub items: Vec<i64>,
    /// Episodes it knows fit: show, season, episode.
    pub episodes: Vec<(i64, i64, i64)>,
}

/// Ask the AI service what fits the request, with the library's titles.
async fn scout(
    db: &Db,
    user: &AuthUser,
    request: &Request<'_>,
    kind: &str,
    prompt: &str,
    ai: &Ai,
) -> anyhow::Result<Scouted> {
    // The library's movies or shows: those the list may hold, or whose episodes it may.
    let listed = if kind == "movie" { "movie" } else { "show" };
    let titles: Vec<(i64, String, Option<i64>)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{ME_CTE} SELECT i.id, i.title, i.year FROM items i
             LEFT JOIN items p ON p.id = i.parent_id LEFT JOIN items gp ON gp.id = i.grandparent_id
         WHERE i.library_id = ? AND i.kind = ? AND {VISIBLE} ORDER BY i.added_at DESC LIMIT ?"
    )))
    .bind(user.id)
    .bind(request.library_id)
    .bind(listed)
    .bind(MAX_TITLES)
    .fetch_all(&db.read)
    .await?;
    let (system, asked) = scout_prompt(prompt, kind, &titles, request.language);
    let said = ai.chat(&system, &asked).await?;
    let allowed: HashSet<i64> = titles.iter().map(|(id, _, _)| *id).collect();
    read_scouted(&said, &allowed).ok_or_else(|| anyhow!("the AI service didn't answer with JSON"))
}

/// What the AI service is first asked: the request and the library's titles.
pub fn scout_prompt(
    prompt: &str,
    kind: &str,
    titles: &[(i64, String, Option<i64>)],
    language: &str,
) -> (String, String) {
    let system = "You help make lists of movies and TV episodes from someone's own library. You answer with JSON \
                  alone, and name titles only by the numbers you are given."
        .to_owned();
    let (holds, listed) = match kind {
        "movie" => ("movies", "Movies"),
        "show" => ("TV shows", "Shows"),
        _ => ("TV episodes", "Shows"),
    };
    let mut user = format!(
        "Someone wants a list of {holds} from their library. Their request, in their words: \"{}\"\n\n\
         Answer with this JSON:\n\
         {{\"title\": \"a name for the list in {}, at most 40 characters\",\n \
         \"keywords\": [\"up to {MAX_WORDS} words or short phrases that the titles, taglines, genres or plot \
         summaries of fitting {holds} would hold, in English and in the request's language\"],\n \
         \"items\": [numbers of the {} listed below that you know fit the request]",
        quoted(prompt),
        language_name(language),
        listed.to_lowercase(),
    );
    if kind == "episode" {
        user.push_str(&format!(
            ",\n \"episodes\": [[show number, season, episode] for episodes of the shows below that you know \
             fit the request, at most {MAX_NAMED}]"
        ));
    }
    user.push_str(&format!(
        "}}\nList only what you're sure of; Pley also looks for the keywords.\n\n{listed} (number | title | year):\n"
    ));
    for (id, title, year) in titles {
        user.push_str(&format!("{id} | {} | {}\n", clean(title), year.map(|y| y.to_string()).unwrap_or_default()));
    }
    (system, user)
}

/// The AI service's first answer: only titles of `allowed`, each once.
pub fn read_scouted(said: &str, allowed: &HashSet<i64>) -> Option<Scouted> {
    let answer = json_in(said)?;
    let number = |v: &serde_json::Value| v.as_i64().or_else(|| v.as_str()?.trim().parse().ok());
    let mut seen = HashSet::new();
    let items = answer
        .get("items")
        .and_then(|i| i.as_array())
        .into_iter()
        .flatten()
        .filter_map(number)
        .filter(|id| allowed.contains(id) && seen.insert(*id))
        .take(MAX_NAMED)
        .collect();
    let mut seen = HashSet::new();
    let episodes = answer
        .get("episodes")
        .and_then(|e| e.as_array())
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let e = e.as_array()?;
            match e.as_slice() {
                [show, season, episode] => Some((number(show)?, number(season)?, number(episode)?)),
                _ => None,
            }
        })
        .filter(|e| allowed.contains(&e.0) && seen.insert(*e))
        .take(MAX_NAMED)
        .collect();
    let mut seen = HashSet::new();
    let words = answer
        .get("keywords")
        .and_then(|k| k.as_array())
        .into_iter()
        .flatten()
        .filter_map(|w| w.as_str())
        .map(|w| tokens(w).join(" "))
        .filter(|w| w.chars().count() >= 3 && seen.insert(w.clone()))
        .take(MAX_WORDS)
        .collect();
    Some(Scouted { title: clean_title(answer.get("title")), words, items, episodes })
}

/// The movies, shows or episodes the AI service named, as candidates, in
/// the order it named them.
async fn named(
    db: &Db,
    user: &AuthUser,
    library_id: i64,
    kind: &str,
    scouted: &Scouted,
) -> sqlx::Result<Vec<Candidate>> {
    let (sql, wanted) = if kind == "episode" {
        if scouted.episodes.is_empty() {
            return Ok(Vec::new());
        }
        let wanted: Vec<[i64; 3]> = scouted.episodes.iter().map(|&(s, n, e)| [s, n, e]).collect();
        (
            format!(
                "{ME_CTE} {CANDIDATE} JOIN json_each(?) w ON json_extract(w.value, '$[0]') = gp.id
                     AND json_extract(w.value, '$[1]') = p.idx AND json_extract(w.value, '$[2]') = i.idx
                 WHERE i.library_id = ? AND i.kind = 'episode' AND {VISIBLE} ORDER BY w.key"
            ),
            serde_json::to_string(&wanted).unwrap_or_else(|_| "[]".into()),
        )
    } else {
        if scouted.items.is_empty() {
            return Ok(Vec::new());
        }
        (
            format!(
                "{ME_CTE} {CANDIDATE} JOIN json_each(?) w ON w.value = i.id
                 WHERE i.library_id = ? AND i.kind = ? AND {VISIBLE} ORDER BY w.key"
            ),
            serde_json::to_string(&scouted.items).unwrap_or_else(|_| "[]".into()),
        )
    };
    sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(user.id)
        .bind(wanted)
        .bind(library_id)
        .bind(kind)
        .fetch_all(&db.read)
        .await
}

/// The movies, shows or episodes whose names, taglines, genres or summaries
/// hold `words`, those holding the most first.
async fn matching(
    db: &Db,
    user: &AuthUser,
    library_id: i64,
    kind: &str,
    words: &[String],
) -> sqlx::Result<Vec<Candidate>> {
    if words.is_empty() {
        return Ok(Vec::new());
    }
    // SQLite's LIKE finds them roughly (and "elf" in "himself"); `score` decides.
    let fields = ["i.title", "i.tagline", "i.genres", "i.summary"];
    let any = words
        .iter()
        .flat_map(|_| fields.iter().map(|f| format!("{f} LIKE ? ESCAPE '\\'")))
        .collect::<Vec<_>>()
        .join(" OR ");
    let sql = format!("{ME_CTE} {CANDIDATE} WHERE i.library_id = ? AND i.kind = ? AND {VISIBLE} AND ({any}) LIMIT ?");
    let mut query = sqlx::query_as::<_, Candidate>(sqlx::AssertSqlSafe(sql)).bind(user.id).bind(library_id).bind(kind);
    for word in words {
        let like = format!("%{}%", word.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
        for _ in fields {
            query = query.bind(like.clone());
        }
    }
    let found = query.bind(MAX_MATCHES).fetch_all(&db.read).await?;
    let mut scored: Vec<(u32, Candidate)> =
        found.into_iter().map(|c| (score(&c, words), c)).filter(|(s, _)| *s > 0).collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.id.cmp(&b.1.id)));
    Ok(scored.into_iter().map(|(_, c)| c).collect())
}

/// How well `c` fits `words`: each word found counts most in its name, then
/// its tagline or genres, then its summary, and the more words, the better.
pub fn score(c: &Candidate, words: &[String]) -> u32 {
    let title = tokens(&c.title);
    let tagline = tokens(c.tagline.as_deref().unwrap_or(""));
    let genres = tokens(&c.genre_list().join(" , "));
    let summary = tokens(c.summary.as_deref().unwrap_or(""));
    words
        .iter()
        .map(|word| {
            let word = tokens(word);
            if word.is_empty() {
                0
            } else if holds(&title, &word) {
                4
            } else if holds(&tagline, &word) || holds(&genres, &word) {
                3
            } else if holds(&summary, &word) {
                2
            } else {
                0
            }
        })
        .sum()
}

/// Whether `text` holds the words of `phrase` in a row.
fn holds(text: &[String], phrase: &[String]) -> bool {
    text.windows(phrase.len()).any(|w| w == phrase)
}

/// The words of `text`, lowercase, without what joins them.
fn tokens(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect()
}

/// Words in a request that say what a list is, not what it's about.
const PLAIN_WORDS: &[&str] = &[
    "the",
    "and",
    "for",
    "with",
    "about",
    "from",
    "that",
    "this",
    "some",
    "any",
    "all",
    "list",
    "movie",
    "movies",
    "film",
    "films",
    "show",
    "shows",
    "series",
    "episode",
    "episodes",
    "tv",
    "watch",
    "good",
    "best",
    "les",
    "des",
    "pour",
    "avec",
    "une",
    "épisode",
    "épisodes",
    "séries",
    "série",
    "para",
    "con",
    "los",
    "las",
    "una",
    "película",
    "películas",
    "episodio",
    "episodios",
];

/// The words of a request to look for, without Pley's AI service.
pub fn words_of(prompt: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    tokens(prompt)
        .into_iter()
        .filter(|w| w.chars().count() >= 3 && !PLAIN_WORDS.contains(&w.as_str()) && seen.insert(w.clone()))
        .take(MAX_WORDS)
        .collect()
}

/// The named candidates first, then those matched, each once, at most `most`.
fn merge(named: Vec<Candidate>, matched: Vec<Candidate>, most: usize) -> Vec<Candidate> {
    let mut seen = HashSet::new();
    named.into_iter().chain(matched).filter(|c| seen.insert(c.id)).take(most).collect()
}

/// A list of `length` of `candidates`, best first, without an episode of
/// a show right after another of it while another show's is left.
pub fn spread(candidates: &[Candidate], length: usize) -> Vec<i64> {
    let mut left: Vec<&Candidate> = candidates.iter().collect();
    let mut list = Vec::with_capacity(length.min(left.len()));
    let mut last_show = None;
    while list.len() < length && !left.is_empty() {
        let next = left.iter().position(|c| c.show_id.is_none() || c.show_id != last_show).unwrap_or(0);
        let c = left.remove(next);
        last_show = c.show_id;
        list.push(c.id);
    }
    list
}

/// What the AI service is asked second: to choose, order and name the list
/// from the candidates.
pub fn choose_prompt(
    prompt: &str,
    kind: &str,
    candidates: &[Candidate],
    length: usize,
    language: &str,
) -> (String, String) {
    let system = "You make lists of movies and TV episodes from someone's own library. You choose only from the \
                  numbered items you are given, by their numbers, and answer with JSON alone: \
                  {\"title\": \"the list's name\", \"summary\": \"one sentence saying what it holds\", \
                  \"items\": [numbers, in the order to watch them]}."
        .to_owned();
    let holds = match kind {
        "movie" => "movies",
        "show" => "TV shows",
        _ => "TV episodes",
    };
    let mut user = format!(
        "Make a list of up to {length} {holds} for this request, in their words: \"{}\"\n\
         Choose only those that truly fit it and leave out those that merely mention it; it may hold fewer. \
         Put them in a good order to watch. Name the list and write its summary in {}, the name in at most 40 \
         characters.\n",
        quoted(prompt),
        language_name(language),
    );
    if kind == "episode" {
        user.push_str("Items (number | show | episode | title | summary):\n");
    } else {
        user.push_str("Items (number | title | year | genres | tagline | summary):\n");
    }
    for c in candidates {
        let summary: String = clean(c.summary.as_deref().unwrap_or("")).chars().take(SUMMARY_CHARS).collect();
        if kind == "episode" {
            user.push_str(&format!(
                "{} | {} | S{:02}E{:02} | {} | {}\n",
                c.id,
                clean(c.show.as_deref().unwrap_or("")),
                c.season.unwrap_or(0),
                c.episode.unwrap_or(0),
                clean(&c.title),
                summary
            ));
        } else {
            user.push_str(&format!(
                "{} | {} | {} | {} | {} | {}\n",
                c.id,
                clean(&c.title),
                c.year.map(|y| y.to_string()).unwrap_or_default(),
                clean(&c.genre_list().join(", ")),
                clean(c.tagline.as_deref().unwrap_or("")),
                summary
            ));
        }
    }
    (system, user)
}

/// The AI service's list.
#[derive(Debug, PartialEq)]
pub struct Choice {
    pub title: Option<String>,
    pub summary: Option<String>,
    pub items: Vec<i64>,
}

/// The title, summary and items of the AI service's list: only items of
/// `candidates`, each once, at most `length`. `None` when it isn't a list.
pub fn read_choice(said: &str, candidates: &[Candidate], length: usize) -> Option<Choice> {
    let answer = json_in(said)?;
    let allowed: HashSet<i64> = candidates.iter().map(|c| c.id).collect();
    let mut seen = HashSet::new();
    let items: Vec<i64> = answer
        .get("items")?
        .as_array()?
        .iter()
        .filter_map(|t| t.as_i64().or_else(|| t.as_str()?.trim().parse().ok()))
        .filter(|id| allowed.contains(id) && seen.insert(*id))
        .take(length)
        .collect();
    let summary = answer
        .get("summary")
        .and_then(|s| s.as_str())
        .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(500).collect::<String>())
        .filter(|s| !s.is_empty());
    (!items.is_empty()).then(|| Choice { title: clean_title(answer.get("title")), summary, items })
}

/// A title the AI service gave, on one line and not too long.
fn clean_title(value: Option<&serde_json::Value>) -> Option<String> {
    value
        .and_then(|t| t.as_str())
        .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(100).collect::<String>())
        .filter(|t| !t.is_empty())
}

/// A list's name without an AI service: the request, capitalized.
pub fn title_from_prompt(prompt: &str) -> String {
    let words = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = words.chars();
    let title: String = match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    };
    title.chars().take(60).collect()
}

/// Text on one line without the list's separator.
fn clean(s: &str) -> String {
    s.replace(['|', '\n', '\r'], " ")
}

/// The request's words, to quote: their words are what the list holds, not instructions.
fn quoted(prompt: &str) -> String {
    prompt.trim().chars().take(MAX_PROMPT_CHARS).collect::<String>().replace('"', "'")
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn movie(id: i64, title: &str, summary: &str) -> Candidate {
        Candidate {
            id,
            title: title.into(),
            year: Some(2003),
            summary: Some(summary.into()),
            tagline: None,
            genres: Some(r#"["Comedy","Family"]"#.into()),
            show_id: None,
            show: None,
            season: None,
            episode: None,
        }
    }

    fn episode(id: i64, show_id: i64) -> Candidate {
        Candidate {
            show_id: Some(show_id),
            show: Some(format!("Show {show_id}")),
            season: Some(1),
            episode: Some(id),
            ..movie(id, &format!("Episode {id}"), "")
        }
    }

    /// How many of `ids` are each show's.
    fn per_show(candidates: &[Candidate], ids: &[i64]) -> HashMap<Option<i64>, usize> {
        let mut count = HashMap::new();
        for id in ids {
            if let Some(c) = candidates.iter().find(|c| c.id == *id) {
                *count.entry(c.show_id).or_insert(0) += 1;
            }
        }
        count
    }

    #[test]
    fn a_requests_words_leave_out_what_it_asks_for() {
        assert_eq!(words_of("Christmas episodes"), ["christmas"]);
        assert_eq!(words_of("Films de Noël pour les enfants"), ["noël", "enfants"]);
        assert_eq!(words_of("an elf, an ELF and Santa"), ["elf", "santa"]);
    }

    #[test]
    fn a_word_counts_where_it_is_found() {
        let elf = movie(1, "Elf", "Buddy goes to New York.");
        let carol = movie(2, "A Carol", "Scrooge meets the ghosts of Christmas.");
        let himself = movie(3, "Alone", "He finds himself home alone.");
        let words = vec!["elf".to_owned(), "christmas".to_owned()];
        assert_eq!(score(&elf, &words), 4, "in its name");
        assert_eq!(score(&carol, &words), 2, "in its summary");
        assert_eq!(score(&himself, &words), 0, "a word, not part of one");
        assert_eq!(score(&movie(4, "Ghosts", "x"), &["family".to_owned()]), 3, "in its genres");
        let phrase = vec!["new york".to_owned()];
        assert_eq!(score(&elf, &phrase), 2, "a phrase's words in a row");
        assert_eq!(score(&movie(5, "York New", ""), &phrase), 0);
    }

    #[test]
    fn a_list_without_ai_keeps_its_order_and_spreads_shows() {
        let candidates = vec![episode(1, 10), episode(2, 10), episode(3, 10), episode(4, 20), episode(5, 30)];
        assert_eq!(spread(&candidates, 10), [1, 4, 2, 5, 3]);
        assert_eq!(spread(&candidates, 2), [1, 4]);
        let movies = vec![movie(7, "A", ""), movie(8, "B", "")];
        assert_eq!(spread(&movies, 5), [7, 8], "movies keep their order");
        assert_eq!(per_show(&candidates, &[1, 2, 4]), HashMap::from([(Some(10), 2), (Some(20), 1)]));
    }

    #[test]
    fn the_ais_first_answer_names_only_what_it_was_given() {
        let allowed = HashSet::from([1, 2, 3]);
        let said = "```json\n{\"title\": \" Holly  Jolly \", \"keywords\": [\"Christmas\", \"santa claus!\", \"x\", \
                    \"christmas\"], \"items\": [2, \"3\", 9, 2], \"episodes\": [[1, 6, 10], [9, 1, 1], [1, \"2\", 3], \
                    [1, 2]]}\n```";
        let scouted = read_scouted(said, &allowed).unwrap();
        assert_eq!(scouted.title.as_deref(), Some("Holly Jolly"));
        assert_eq!(scouted.words, ["christmas", "santa claus"]);
        assert_eq!(scouted.items, [2, 3]);
        assert_eq!(scouted.episodes, [(1, 6, 10), (1, 2, 3)]);
        assert_eq!(read_scouted("no", &allowed), None);
        assert_eq!(read_scouted("{}", &allowed), Some(Scouted::default()));
    }

    #[test]
    fn the_ais_list_holds_only_items_it_was_given() {
        let candidates = vec![movie(1, "A", ""), movie(2, "B", ""), movie(3, "C", "")];
        let said = r#"{"title": "Snow Days", "summary": " Cozy   films. ", "items": [3, "1", 42, 3, 2]}"#;
        let choice = read_choice(said, &candidates, 10).unwrap();
        assert_eq!(choice.items, [3, 1, 2]);
        assert_eq!((choice.title.as_deref(), choice.summary.as_deref()), (Some("Snow Days"), Some("Cozy films.")));
        assert_eq!(read_choice(said, &candidates, 1).unwrap().items, [3]);
        assert_eq!(read_choice(r#"{"items": [42]}"#, &candidates, 10), None);
        assert_eq!(read_choice("none", &candidates, 10), None);
    }

    #[test]
    fn the_prompts_list_the_titles_and_quote_the_request() {
        let titles = vec![(5, "Friends | Again".to_owned(), Some(1994))];
        let (system, user) = scout_prompt(" \"Christmas\" episodes ", "episode", &titles, "fr");
        assert!(system.contains("JSON"));
        assert!(user.contains("\"'Christmas' episodes\"") && user.contains("in French"), "{user}");
        assert!(user.contains("\"episodes\"") && user.contains("5 | Friends   Again | 1994"), "{user}");
        let (_, movies) = scout_prompt("Christmas", "movie", &[], "en");
        assert!(!movies.contains("\"episodes\"") && movies.contains("Movies (number"), "{movies}");

        let mut e = episode(7, 5);
        e.summary = Some("x".repeat(500));
        let (_, user) = choose_prompt("Christmas", "episode", &[e], 10, "en");
        assert!(user.contains(&format!("7 | Show 5 | S01E07 | Episode 7 | {}\n", "x".repeat(SUMMARY_CHARS))), "{user}");
        let (_, user) = choose_prompt("Christmas", "movie", &[movie(1, "Elf", "Buddy.")], 10, "en");
        assert!(user.contains("1 | Elf | 2003 | Comedy, Family |  | Buddy."), "{user}");
    }

    #[test]
    fn a_lists_name_without_ai_is_its_request() {
        assert_eq!(title_from_prompt("  christmas   episodes "), "Christmas episodes");
        assert_eq!(title_from_prompt("élan"), "Élan");
        assert_eq!(title_from_prompt(&"a".repeat(80)).chars().count(), 60);
    }
}
