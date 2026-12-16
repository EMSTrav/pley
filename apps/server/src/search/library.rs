//! Titles and people: found through the full-text indexes of the database
//! (`items_fts`, `people_fts`, and `items_summary_fts` for movies' and
//! shows' taglines and summaries), with the words
//! of the first two and the pieces of every title and name kept in memory
//! (an [`Index`]).

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::fuzzy::{self, Reading, Words};
use super::text::{Query, closeness, index_words, match_rank};
use super::trigram::Trigrams;
use crate::catalog::{self, ItemRow, ME_CTE, VISIBLE};
use crate::db::Db;
use crate::people::{PersonSummary, photo_url};

/// What a search looks at before choosing what to show, at most.
const CANDIDATES: i64 = 300;

/// Kinds of items search never finds: extras, and audiobooks' parts, which
/// are their book's files ("Chapter 1", "01", or the book's own title for a
/// book in one file) and would crowd out what the [`CANDIDATES`] are for.
const UNSEARCHED: &str = "('extra', 'part')";

/// How alike a title or name must be to the search to be found when its
/// words find nothing (see [`super::text::similarity`]).
const NEAR: f32 = 0.8;

/// The fewest letters a word of a search needs for summaries to be
/// searched, and to be found where it only begins a word of theirs: "the"
/// and "his" are in nearly every one.
const SUMMARY_WORD: usize = 4;

/// How many summaries a word of a search may be in and still tell them
/// apart, at least (see [`too_common`]).
const COMMON: i64 = 100;

/// How often the index is checked against the library (a cheap query).
const CHECKED: Duration = Duration::from_secs(5);

/// How often it is read again at most: a scan changes the library many
/// times a second, and words half a minute old still read slips well.
const READ: Duration = Duration::from_secs(30);

/// The words of the library's titles and people's names, and their pieces,
/// read from the database when first searched and again after the library
/// changes. Only in memory: nothing of it is written anywhere.
#[derive(Default)]
pub struct Index {
    held: Mutex<Option<Holding>>,
    /// One reading at a time; searches meanwhile use what's held.
    reading: tokio::sync::Mutex<()>,
}

#[derive(Clone)]
struct Holding {
    held: Arc<Held>,
    read_at: Instant,
    checked_at: Instant,
}

#[derive(Default)]
struct Held {
    /// What the library was when read (see [`changes`]).
    changes: Changes,
    titles: Words,
    names: Words,
    title_pieces: Trigrams,
    name_pieces: Trigrams,
    /// How many movies and shows `items_summary_fts` holds, unless it
    /// couldn't be counted.
    summaries: Option<i64>,
}

impl std::fmt::Debug for Index {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("search::Index")
    }
}

impl Index {
    /// What the index holds, read again when the library changed. When it
    /// can't be read, search goes on with what it held (or nothing: words are
    /// then found as typed only) and reads it again later.
    async fn get(&self, db: &Db) -> Arc<Held> {
        let holding = self.held.lock().unwrap().clone();
        if let Some(h) = &holding
            && h.checked_at.elapsed() < CHECKED
        {
            return h.held.clone();
        }
        let _reading = match (self.reading.try_lock(), &holding) {
            (Ok(guard), _) => guard,
            (Err(_), Some(h)) => return h.held.clone(),
            (Err(_), None) => self.reading.lock().await,
        };
        // Checked by another search while this one waited.
        let holding = self.held.lock().unwrap().clone();
        if let Some(h) = &holding
            && h.checked_at.elapsed() < CHECKED
        {
            return h.held.clone();
        }
        let checked = Instant::now();
        let fresh = match (changes(db).await, holding) {
            (Ok(now), Some(h)) if h.held.changes == now || h.read_at.elapsed() < READ => {
                Holding { checked_at: checked, ..h }
            }
            (Ok(now), holding) => match read(db, now).await {
                Ok(held) => Holding { held: Arc::new(held), read_at: checked, checked_at: checked },
                Err(e) => {
                    tracing::warn!("search: the library's words weren't read: {e}");
                    keep(holding, checked)
                }
            },
            (Err(e), holding) => {
                tracing::warn!("search: the library's changes weren't read: {e}");
                keep(holding, checked)
            }
        };
        let held = fresh.held.clone();
        *self.held.lock().unwrap() = Some(fresh);
        held
    }
}

/// What was held, or nothing, until the next try.
fn keep(holding: Option<Holding>, checked: Instant) -> Holding {
    holding.map(|h| Holding { checked_at: checked, ..h }).unwrap_or_else(|| Holding {
        held: Arc::default(),
        read_at: checked,
        checked_at: checked,
    })
}

/// What changes with the titles and names: the libraries' listing versions
/// (bumped by every change to an item), the people (renamed ones by their
/// `updated_at`) and their credits.
type Changes = (i64, i64, i64, i64);

async fn changes(db: &Db) -> sqlx::Result<Changes> {
    sqlx::query_as(
        "SELECT (SELECT COALESCE(SUM(version), 0) FROM listing_versions WHERE scope = 'library'),
                (SELECT COUNT(*) FROM people), (SELECT COALESCE(MAX(updated_at), 0) FROM people),
                (SELECT COUNT(*) FROM item_people)",
    )
    .fetch_one(&db.read)
    .await
}

async fn read(db: &Db, changes: Changes) -> sqlx::Result<Held> {
    let mut conn = db.read.acquire().await?;
    // The indexes' words, through tables of the connection's own (temp)
    // schema: nothing is added to the database.
    for (table, index) in [("search_title_words", "items_fts"), ("search_name_words", "people_fts")] {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "CREATE VIRTUAL TABLE IF NOT EXISTS temp.{table} USING fts5vocab(main, {index}, row)"
        )))
        .execute(&mut *conn)
        .await?;
    }
    let title_words: Vec<(String, i64)> =
        sqlx::query_as("SELECT term, doc FROM temp.search_title_words").fetch_all(&mut *conn).await?;
    let name_words: Vec<(String, i64)> =
        sqlx::query_as("SELECT term, doc FROM temp.search_name_words").fetch_all(&mut *conn).await?;
    let titles: Vec<(i64, String, Option<String>)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT id, title, original_title FROM items WHERE kind NOT IN {UNSEARCHED}"
    )))
    .fetch_all(&mut *conn)
    .await?;
    let names: Vec<(i64, String)> = sqlx::query_as(
        "SELECT id, name FROM people WHERE EXISTS (SELECT 1 FROM item_people c WHERE c.person_id = people.id)",
    )
    .fetch_all(&mut *conn)
    .await?;
    // One row for each item the index holds. Summaries never fail a search,
    // nor keep titles from being read again.
    let summaries: Option<i64> = sqlx::query_scalar("SELECT COUNT(*) FROM items_summary_fts_docsize")
        .fetch_one(&mut *conn)
        .await
        .inspect_err(|e| tracing::warn!("search: the summaries' index wasn't counted: {e}"))
        .ok();
    drop(conn);
    let held = tokio::task::spawn_blocking(move || {
        let count = |words: Vec<(String, i64)>| Words::new(words.into_iter().map(|(w, n)| (w, n as u32)));
        let title_names = titles.into_iter().flat_map(|(id, title, original)| {
            let original = original.filter(|o| *o != title);
            std::iter::once((id, title)).chain(original.map(|o| (id, o)))
        });
        Held {
            changes,
            titles: count(title_words),
            names: count(name_words),
            title_pieces: Trigrams::new(title_names),
            name_pieces: Trigrams::new(names),
            summaries,
        }
    })
    .await
    .map_err(|e| sqlx::Error::Protocol(format!("reading the search index: {e}")))?;
    tracing::debug!(
        titles = held.title_pieces.len(),
        names = held.name_pieces.len(),
        words = held.titles.len() + held.names.len(),
        "search index read"
    );
    Ok(held)
}

/// What `pieces` of the index finds alike to `query`: on a thread of its
/// own, as the first search to need them works the pieces out.
async fn alike(index: &Arc<Held>, pieces: fn(&Held) -> &Trigrams, query: String) -> sqlx::Result<Vec<i64>> {
    let index = index.clone();
    tokio::task::spawn_blocking(move || pieces(&index).near(&query, NEAR))
        .await
        .map_err(|e| sqlx::Error::Protocol(format!("searching: {e}")))
}

/// A query FTS5 can't read finds nothing (the words are quoted, so this is
/// for what quoting misses).
fn unless_unreadable<T: Default>(result: sqlx::Result<T>) -> sqlx::Result<T> {
    match result {
        Err(sqlx::Error::Database(e)) if e.message().contains("fts5") => Ok(T::default()),
        other => other,
    }
}

/// Titles `user_id` may see that `input` finds, at most `limit`: by kind
/// (movies, shows, seasons, episodes, then music, then audiobooks), the
/// closest matches first in each.
///
/// Every word of `input` begins a word of the title (or of its original
/// title); a year at the end narrows them to that year's; a word the
/// library doesn't have is read as the closest it has (see
/// [`fuzzy::read`]). When that finds nothing, titles alike enough are found.
/// Movies and shows whose tagline, summary and title have the words between
/// them come too, in the room the titles leave (see [`matching_summaries`]),
/// as [`arrange`] orders them. Summaries never fail a search: when they
/// can't be read, the titles come alone.
pub async fn items(db: &Db, user_id: i64, input: &str, limit: i64) -> sqlx::Result<Vec<ItemRow>> {
    let query = Query::parse(input);
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let limit = limit.max(0) as usize;
    let found = titles(db, user_id, &query, limit as i64).await?;
    let mut summaries = Vec::new();
    if found.rows.len() < limit {
        // The year does to summaries what it did to titles.
        let readings = match found.year {
            Year::Absent => vec![(query.words.clone(), query.written.clone(), None)],
            Year::Narrows(year) => vec![(query.words.clone(), query.written.clone(), Some(year))],
            Year::Word => vec![(query.all_words(), query.all_written(), None)],
            Year::Unknown => vec![
                (query.words.clone(), query.written.clone(), query.year),
                (query.all_words(), query.all_written(), None),
            ],
        };
        for (words, written, year) in readings {
            match matching_summaries(db, user_id, &found, (&words, &written), year, limit as i64).await {
                Ok(found) => summaries = found,
                Err(e) => tracing::warn!("search: summaries weren't searched: {e}"),
            }
            if !summaries.is_empty() {
                break;
            }
        }
    }
    let ids: Vec<i64> = summaries.iter().map(|&(id, _)| id).collect();
    let rows = catalog::items_by_ids(db, user_id, &ids).await.unwrap_or_else(|e| {
        tracing::warn!("search: titles found by their summary weren't read: {e}");
        Vec::new()
    });
    let whole: std::collections::HashSet<i64> = summaries.iter().filter(|s| s.1).map(|s| s.0).collect();
    let (whole, partly) = rows.into_iter().partition(|r| whole.contains(&r.id));
    // A title guessed that a summary finds comes as the summary does.
    let mut guessed = found.guessed;
    guessed.retain(|r| !ids.contains(&r.id));
    Ok(arrange(found.rows, whole, guessed, partly, limit))
}

/// The `limit` best of what a search found, in the order search shows it:
/// titles with the words as typed, or alike to the whole search (`titles`),
/// then movies and shows whose summary has every word whole (`whole`), then
/// the titles found only by reading a word as another (`guessed`),
/// then summaries where a word only begins one of theirs (`partly`), each
/// by kind, the best first in each, so a title named comes before any
/// summary whatever its kind. A word that is whole in a summary was meant as
/// typed, and the titles read from it as another word are guesses ("heist"
/// read as "hoist"); a slip is seldom a word of any summary ("matirx"), so
/// titles read from slips keep their place.
fn arrange(
    titles: Vec<ItemRow>,
    whole: Vec<ItemRow>,
    guessed: Vec<ItemRow>,
    partly: Vec<ItemRow>,
    limit: usize,
) -> Vec<ItemRow> {
    // Stable: the best first in each kind. Titles come by kind already.
    let by_kind = |mut rows: Vec<ItemRow>| {
        rows.sort_by_key(|r| search_order(&r.kind));
        rows
    };
    titles.into_iter().chain(by_kind(whole)).chain(guessed).chain(by_kind(partly)).take(limit).collect()
}

/// What a search found by titles.
struct Titles {
    /// The best of those with the words as typed, or alike to the whole
    /// search when none has them, ranked (see [`rank_items`]).
    rows: Vec<ItemRow>,
    /// The best of those found only by reading a word as another, ranked.
    guessed: Vec<ItemRow>,
    /// Every title of `rows`, the best or not: no
    /// summary brings them again. As many as a search reads, more than it
    /// shows, so those it doesn't read leave it no room for summaries.
    typed: std::collections::HashSet<i64>,
    year: Year,
    /// How many movies and shows the summaries' index held, if counted.
    summaries: Option<i64>,
}

/// What a search's year did to the titles found.
enum Year {
    /// It has none.
    Absent,
    /// It narrowed them to the titles of its years.
    Narrows(i64),
    /// It was a word of their titles ("Blade Runner 2049").
    Word,
    /// Neither found a title.
    Unknown,
}

async fn titles(db: &Db, user_id: i64, query: &Query, limit: i64) -> sqlx::Result<Titles> {
    let index = db.search.get(db).await;
    let mut reading = fuzzy::read(&query.words, &index.titles).or_written(&query.words, &query.written);
    let mut ids = matching_items(db, user_id, &reading, query.year).await?;
    let mut year = match query.year {
        None => Year::Absent,
        Some(year) if !ids.is_empty() => Year::Narrows(year),
        Some(_) => Year::Unknown,
    };
    if ids.is_empty() && query.year.is_some() {
        // No title of that year: the year is part of the title ("2001: …", "Blade Runner 2049").
        let words = query.all_words();
        reading = fuzzy::read(&words, &index.titles).or_written(&words, &query.all_written());
        ids = matching_items(db, user_id, &reading, None).await?;
        if !ids.is_empty() {
            year = Year::Word;
        }
    }
    let mut rows = catalog::items_by_ids(db, user_id, &ids).await?;
    let mut found_alike = false;
    if rows.is_empty() {
        let near = alike(&index, |held| &held.title_pieces, query.all_text()).await?;
        rows = catalog::items_by_ids(db, user_id, &near[..near.len().min(CANDIDATES as usize)]).await?;
        found_alike = true;
    }
    // Those found only by words read as others are guesses; titles alike to
    // the whole search are the closest it has, as titles with the words are.
    let (mut rows, mut guessed): (Vec<ItemRow>, Vec<ItemRow>) = if reading.corrected && !found_alike {
        let (words, year) = match year {
            Year::Word => (query.all_words(), None),
            Year::Narrows(year) => (query.words.clone(), Some(year)),
            _ => (query.words.clone(), None),
        };
        let typed = matching_items(db, user_id, &Reading::as_typed(&words), year).await?;
        rows.into_iter().partition(|r| typed.contains(&r.id))
    } else {
        (rows, Vec::new())
    };
    let typed = rows.iter().map(|r| r.id).collect();
    let limit = limit.max(0) as usize;
    rank_items(&mut rows, query.text(), found_alike, limit);
    rank_items(&mut guessed, query.text(), true, limit.saturating_sub(rows.len()));
    Ok(Titles { rows, guessed, typed, year, summaries: index.summaries })
}

async fn matching_items(db: &Db, user_id: i64, reading: &Reading, year: Option<i64>) -> sqlx::Result<Vec<i64>> {
    let Some(fts) = reading.fts() else { return Ok(Vec::new()) };
    let years = if year.is_some() { "AND i.year BETWEEN ? AND ?" } else { "" };
    let sql = format!(
        "{ME_CTE} SELECT i.id FROM items_fts f JOIN items i ON i.id = f.rowid
             LEFT JOIN items p ON p.id = i.parent_id LEFT JOIN items gp ON gp.id = i.grandparent_id
         WHERE items_fts MATCH ? AND i.kind NOT IN {UNSEARCHED} AND {VISIBLE} {years}
         ORDER BY f.rank LIMIT ?"
    );
    let mut q = sqlx::query_scalar(sqlx::AssertSqlSafe(sql)).bind(user_id).bind(fts);
    if let Some(year) = year {
        q = q.bind(year - 1).bind(year + 1);
    }
    unless_unreadable(q.bind(CANDIDATES).fetch_all(&db.read).await)
}

/// The ids of the movies and shows whose tagline, summary and title have
/// every one of `words` between them (`items_summary_fts`), the closest
/// first (see [`rank_summaries`]), but for those the search finds with the
/// words as typed in their title (`titles`).
/// First those with every word whole, then, while fewer than `limit`, those
/// where a long word only begins one of theirs ("starring" for "star").
///
/// Only for a search with a word that tells summaries apart: of
/// [`SUMMARY_WORD`] letters or more (two in Chinese, Japanese and Korean,
/// whose words are short), not a number, and in few enough of them (see
/// [`too_common`]). Only such a
/// word is looked for by its beginning, when its beginning is in few enough
/// too: short or common ones would make the index read most of itself.
/// `words` are folded as the index folded the summaries (see
/// [`Query::words`]), with each as `written` where that's another way; words
/// read as others are the titles' own.
async fn matching_summaries(
    db: &Db,
    user_id: i64,
    titles: &Titles,
    (words, written): (&[String], &[Option<String>]),
    year: Option<i64>,
    limit: i64,
) -> sqlx::Result<Vec<(i64, bool)>> {
    if !words.iter().any(|w| is_long(w)) {
        return Ok(Vec::new());
    }
    let mut conn = db.read.acquire().await?;
    // Counted again when the index's count failed, rather than taken as none.
    let summaries = match titles.summaries {
        Some(summaries) => summaries,
        None => sqlx::query_scalar("SELECT COUNT(*) FROM items_summary_fts_docsize").fetch_one(&mut *conn).await?,
    };
    let mut telling = Vec::new();
    for word in words.iter().filter(|w| is_long(w)) {
        if !is_common(&mut conn, &quoted(word, word.chars().any(is_cjk)), summaries).await? {
            telling.push(word.as_str());
        }
    }
    if telling.is_empty() {
        return Ok(Vec::new());
    }
    let wanted = limit.clamp(0, CANDIDATES);
    let titled = serde_json::to_string(&titles.typed.iter().collect::<Vec<_>>()).unwrap_or_else(|_| "[]".into());
    // Those with a word that tells them apart in their title come first, so the cut keeps them.
    let some_in_title = telling.iter().map(|w| quoted(w, true)).collect::<Vec<_>>().join(" OR ");
    let years = if year.is_some() { "AND i.year BETWEEN ? AND ?" } else { "" };
    // A rating on too few votes means nothing: one voter's 10 isn't above thousands' 8.
    let min_votes = crate::discover::MIN_VOTES;
    let sql = format!(
        "{ME_CTE} SELECT i.id, i.title, i.original_title
         FROM items_summary_fts f JOIN items i ON i.id = f.rowid
             LEFT JOIN items p ON p.id = i.parent_id LEFT JOIN items gp ON gp.id = i.grandparent_id
         WHERE items_summary_fts MATCH ? AND {VISIBLE} {years}
             AND i.id NOT IN (SELECT value FROM json_each(?))
         ORDER BY i.id IN (SELECT rowid FROM items_fts WHERE items_fts MATCH ?) DESC,
             CASE WHEN i.rating_votes < {min_votes} THEN NULL ELSE i.rating END DESC, i.sort_title
         LIMIT ?"
    );
    let mut found: Vec<(Titled, bool)> = Vec::new();
    for pass in [Pass::Whole, Pass::Begun] {
        let whole = matches!(pass, Pass::Whole);
        if !whole && found.len() as i64 >= wanted {
            break;
        }
        let more = async {
            let mut begun = Vec::new();
            if !whole {
                for &word in telling.iter().filter(|w| !w.chars().any(is_cjk)) {
                    if !is_common(&mut conn, &quoted(word, true), summaries).await? {
                        begun.push(word);
                    }
                }
                for word in beside_cjk(words) {
                    if !begun.contains(&word) {
                        begun.push(word);
                    }
                }
                if begun.is_empty() {
                    return Ok(Vec::new());
                }
            }
            let mut q = sqlx::query_as::<_, Titled>(sqlx::AssertSqlSafe(sql.as_str()))
                .bind(user_id)
                .bind(summary_fts(words, written, &begun));
            if let Some(year) = year {
                q = q.bind(year - 1).bind(year + 1);
            }
            q = q.bind(&titled);
            let q = q.bind(&some_in_title).bind(CANDIDATES + found.len() as i64);
            unless_unreadable(q.fetch_all(&mut *conn).await)
        };
        let more = match (more.await, whole) {
            (Ok(more), _) => more,
            (Err(e), true) => return Err(e),
            // What every word found whole still counts.
            (Err(e), false) => {
                tracing::warn!("search: summaries weren't searched by words' beginnings: {e}");
                Vec::new()
            }
        };
        for row in more {
            if !found.iter().any(|(f, _)| f.0 == row.0) {
                found.push((row, whole));
            }
        }
    }
    Ok(rank_summaries(found, &telling))
}

/// Whether `term` is in too many of the index's `summaries` to tell them
/// apart (see [`too_common`]). The index counts it as a search matches it,
/// its tokenizer folding it, and stops counting past what's too many.
async fn is_common(conn: &mut sqlx::SqliteConnection, term: &str, summaries: i64) -> sqlx::Result<bool> {
    let most = COMMON.max(summaries / 20);
    let docs: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM (SELECT 1 FROM items_summary_fts WHERE items_summary_fts MATCH ? LIMIT ?)",
    )
    .bind(term)
    .bind(most + 1)
    .fetch_one(conn)
    .await?;
    Ok(too_common(docs, summaries))
}

/// The words of a search in Chinese, Japanese or Korean that aren't, of
/// three letters or more or two digits ("CIA", "007"): their text puts no
/// space between such a word and what follows ("CIA는", "2049年"), so they
/// are found by their beginning too. Single letters aren't, as those would
/// make the index read most of itself.
fn beside_cjk(words: &[String]) -> impl Iterator<Item = &str> {
    let cjk = words.iter().any(|w| w.chars().all(is_cjk));
    words.iter().map(String::as_str).filter(move |w| {
        let letters = w.chars().count();
        cjk && !w.chars().all(is_cjk) && (letters >= 3 || (letters >= 2 && w.chars().all(char::is_numeric)))
    })
}

/// How [`matching_summaries`] looks for words: every one whole, then
/// those that tell summaries apart by their beginning.
enum Pass {
    Whole,
    Begun,
}

/// Whether a word of a search tells summaries apart by its length (see
/// [`matching_summaries`]); a number never does.
fn is_long(word: &str) -> bool {
    let letters = word.chars().count();
    !word.chars().all(char::is_numeric) && (letters >= SUMMARY_WORD || (letters >= 2 && word.chars().all(is_cjk)))
}

/// Whether a word in `docs` of the index's `summaries` is too common to tell
/// them apart ("with", "from", "dans", "nicht"): in more than a twentieth of
/// them, and in more than [`COMMON`], so a small library's words all count.
fn too_common(docs: i64, summaries: i64) -> bool {
    docs > COMMON.max(summaries / 20)
}

/// `words` as `items_summary_fts` matches them: every one whole but those
/// `begun`, found by their beginning. Words with Chinese, Japanese or
/// Korean in them are always begun: the tokenizer keeps a run of them as
/// one word, so a word of them is found where a run begins.
fn summary_fts(words: &[String], written: &[Option<String>], begun: &[&str]) -> String {
    let begins = |w: &str| w.chars().any(is_cjk) || begun.contains(&w);
    let written = written.iter().chain(std::iter::repeat(&None));
    words
        .iter()
        .zip(written)
        .map(|(w, written)| match written {
            // Written in compatibility forms ("第２次"): found as written too.
            Some(written) => format!("({} OR {})", quoted(w, begins(w)), quoted(written, begins(w))),
            None => quoted(w, begins(w)),
        })
        .collect::<Vec<_>>()
        .join(" AND ")
}

/// `word` quoted for FTS5, as a word's beginning when `begins`.
fn quoted(word: &str, begins: bool) -> String {
    format!("\"{}\"{}", word.replace('"', "\"\""), if begins { "*" } else { "" })
}

/// An item found by its summary: id, title, original title.
type Titled = (i64, String, Option<String>);

/// The ids of `found` (the best rated first), each with whether its words
/// are whole, the closest to `words` (those that tell summaries apart)
/// first: those with the most of the words beginning words of their title
/// ("matrix neo" finds The Matrix before a film about it), then those with
/// every word whole, then the best rated.
fn rank_summaries(found: Vec<(Titled, bool)>, words: &[&str]) -> Vec<(i64, bool)> {
    let words: Vec<Vec<String>> = words.iter().map(|w| index_words(w)).filter(|w| !w.is_empty()).collect();
    let mut ranked: Vec<(std::cmp::Reverse<usize>, bool, i64)> = found
        .into_iter()
        .map(|((id, title, original), whole)| {
            let titled: Vec<String> = [Some(title), original].iter().flatten().flat_map(|t| index_words(t)).collect();
            let begins = |piece: &String| titled.iter().any(|t| t.starts_with(piece.as_str()));
            let in_title = words.iter().filter(|pieces| pieces.iter().all(begins)).count();
            (std::cmp::Reverse(in_title), !whole, id)
        })
        .collect();
    // Stable: the best rated first among equals.
    ranked.sort_by_key(|&(in_title, part, _)| (in_title, part));
    ranked.into_iter().map(|(_, part, id)| (id, !part)).collect()
}

/// Whether `c` is a letter of Chinese, Japanese or Korean.
fn is_cjk(c: char) -> bool {
    matches!(c,
        '\u{1100}'..='\u{11FF}' // Hangul Jamo
        | '\u{3005}'..='\u{3007}' // 々, 〆, 〇
        | '\u{3040}'..='\u{30FF}' // Hiragana, Katakana
        | '\u{3130}'..='\u{318F}' // Hangul compatibility Jamo
        | '\u{3400}'..='\u{4DBF}' // CJK Extension A
        | '\u{4E00}'..='\u{9FFF}' // CJK Unified Ideographs
        | '\u{AC00}'..='\u{D7AF}' // Hangul syllables
        | '\u{F900}'..='\u{FAFF}' // CJK compatibility ideographs
        | '\u{20000}'..='\u{323AF}' // CJK Extensions B to H
    )
}

/// Where a kind of item comes in search results: movies, shows, seasons
/// and episodes, then music, then audiobooks.
fn search_order(kind: &str) -> u8 {
    match kind {
        "movie" => 0,
        "show" => 1,
        "season" => 2,
        "episode" => 3,
        "artist" => 4,
        "album" => 5,
        "track" => 6,
        "audiobook" => 7,
        _ => 8,
    }
}

/// Keeps the `limit` best of `rows` (in the index's order of relevance) for
/// `text`, the search folded, and puts them in the order search shows them.
/// The best: whole titles, then
/// their beginnings, then a word onwards (a sort title without its "The"
/// counts too), top-level items before seasons, albums, episodes and tracks
/// that match as well, so a large library's episodes don't crowd out the
/// movie whose name was typed. When words were read as others (`near`), the
/// titles closest to what was typed come first among equals.
fn rank_items(rows: &mut Vec<ItemRow>, text: &str, near: bool, limit: usize) {
    let depth = |kind: &str| match kind {
        "movie" | "show" | "artist" | "audiobook" => 0,
        "album" | "season" => 1,
        _ => 2,
    };
    rows.sort_by_cached_key(|r| {
        let rank = match_rank(text, &r.title).min(match_rank(text, &r.sort_title));
        let close = if near {
            closeness(&super::text::fold(&r.title), text).min(closeness(&super::text::fold(&r.sort_title), text))
        } else {
            std::cmp::Reverse(0)
        };
        (rank, close, depth(&r.kind))
    });
    rows.truncate(limit);
    rows.sort_by_key(|r| search_order(&r.kind));
}

/// People whose name `input` finds (as titles are found, see [`items`]),
/// among those credited in items `user_id` may see: the closest names
/// first (the whole name, then its beginning, …), the most credited first
/// among them.
pub async fn people(db: &Db, user_id: i64, input: &str, limit: i64) -> sqlx::Result<Vec<PersonSummary>> {
    let query = Query::parse(input);
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let index = db.search.get(db).await;
    // Names have no years: a year is a word.
    let words = query.all_words();
    let reading = fuzzy::read(&words, &index.names).or_written(&words, &query.all_written());
    let mut rows = match reading.fts() {
        Some(fts) => unless_unreadable(credited(db, user_id, Candidates::Matching(&fts), limit).await)?,
        None => Vec::new(),
    };
    let mut near = reading.corrected;
    if rows.is_empty() {
        let found = alike(&index, |held| &held.name_pieces, query.all_text()).await?;
        let found = serde_json::to_string(&found[..found.len().min(CANDIDATES as usize)]).unwrap_or_default();
        rows = credited(db, user_id, Candidates::Ids(&found), limit).await?;
        near = true;
    }
    let text = query.all_text();
    rows.sort_by_cached_key(|(_, name, _)| {
        let close = if near { closeness(&super::text::fold(name), &text) } else { std::cmp::Reverse(0) };
        (match_rank(&text, name), close)
    });
    rows.truncate(limit.max(0) as usize);
    Ok(rows
        .into_iter()
        .map(|(id, name, photo)| PersonSummary { id, photo_url: photo_url(id, photo.as_deref()), name })
        .collect())
}

/// The people a search looks at.
enum Candidates<'a> {
    /// Those whose name matches an FTS5 query.
    Matching(&'a str),
    /// These, a JSON array of their ids.
    Ids(&'a str),
}

/// Of `candidates`, those credited in items `user_id` may see, most
/// credited first: more than `limit`, for a name typed in full whose person
/// has few credits. Someone with access limits gets the 200 best ranked by
/// the credits they can see.
async fn credited(
    db: &Db,
    user_id: i64,
    candidates: Candidates<'_>,
    limit: i64,
) -> sqlx::Result<Vec<(i64, String, Option<String>)>> {
    let shown = limit.max(100);
    let (from, arg) = match candidates {
        Candidates::Matching(fts) => ("people_fts f JOIN people pe ON pe.id = f.rowid WHERE people_fts MATCH ?", fts),
        Candidates::Ids(ids) => ("people pe WHERE pe.id IN (SELECT value FROM json_each(?))", ids),
    };
    // Labels a profile never sees hide titles from it without an age limit.
    let unrestricted: bool = sqlx::query_scalar(
        "SELECT is_admin OR (all_libraries AND max_age IS NULL
                             AND NOT EXISTS (SELECT 1 FROM user_label_rules r WHERE r.user_id = users.id AND r.kind = 'hide'))
         FROM users WHERE id = ?",
    )
    .bind(user_id)
    .fetch_optional(&db.read)
    .await?
    .unwrap_or(false);
    if unrestricted {
        sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT pe.id, pe.name, pe.photo_url FROM {from}
               AND EXISTS (SELECT 1 FROM item_people c WHERE c.person_id = pe.id)
             ORDER BY (SELECT COUNT(*) FROM item_people c WHERE c.person_id = pe.id) DESC, pe.name LIMIT ?"
        )))
        .bind(arg)
        .bind(shown)
        .fetch_all(&db.read)
        .await
    } else {
        sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "{ME_CTE}, candidates AS (
                 SELECT pe.id, pe.name, pe.photo_url FROM {from}
                 ORDER BY (SELECT COUNT(*) FROM item_people c WHERE c.person_id = pe.id) DESC, pe.name LIMIT 200),
             counted AS (
                 SELECT c.id, c.name, c.photo_url,
                        (SELECT COUNT(*) FROM item_people ip JOIN items i ON i.id = ip.item_id
                             LEFT JOIN items p ON p.id = i.parent_id LEFT JOIN items gp ON gp.id = i.grandparent_id
                         WHERE ip.person_id = c.id AND {VISIBLE}) AS visible
                 FROM candidates c)
             SELECT id, name, photo_url FROM counted WHERE visible > 0 ORDER BY visible DESC, name LIMIT ?"
        )))
        .bind(user_id)
        .bind(arg)
        .bind(shown)
        .fetch_all(&db.read)
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_by_kind_closest_first() {
        let row = |id, kind, title: &str| ItemRow::test_row(id, kind, title);
        let heat = Query::parse("heat");
        // In the index's order: an episode, a longer movie title, an album,
        // the movie of that name, a show beginning with it.
        let mut rows = vec![
            row(1, "episode", "Heat"),
            row(2, "movie", "Heat Wave"),
            row(3, "album", "Heat"),
            row(4, "movie", "Heat"),
            row(5, "show", "Heatwave"),
        ];
        rank_items(&mut rows, heat.text(), false, 10);
        let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
        assert_eq!(ids, [4, 2, 5, 1, 3]);

        // Fewer than found: whole titles stay, the movie and then the album
        // before the episode of the same name.
        let mut rows = vec![
            row(1, "episode", "Heat"),
            row(2, "movie", "Heat Wave"),
            row(3, "album", "Heat"),
            row(4, "movie", "Heat"),
        ];
        rank_items(&mut rows, heat.text(), false, 2);
        let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
        assert_eq!(ids, [4, 3]);

        // A sort title counts: "Office" is the whole of "The Office".
        let office_query = Query::parse("office");
        let mut office = row(1, "show", "The Office");
        office.sort_title = "Office".into();
        let mut rows = vec![row(2, "movie", "Office Space"), office];
        rank_items(&mut rows, office_query.text(), false, 10);
        assert_eq!(rows[1].id, 1);
        rank_items(&mut rows, office_query.text(), false, 1);
        assert_eq!(rows[0].id, 1);
    }

    #[test]
    fn summaries_with_the_words_in_their_title_or_whole_come_first() {
        let found = |id, title: &str, whole| ((id, title.to_owned(), None), whole);
        // The words that tell summaries apart, as matching_summaries gives them.
        let ranked =
            |found, telling: &[&str]| rank_summaries(found, telling).into_iter().map(|f| f.0).collect::<Vec<_>>();
        // As found: every word whole first, then the rest, each the best rated first.
        let matrix = vec![found(3, "Tokyo Nights", true), found(4, "The Matrix", false)];
        assert_eq!(ranked(matrix, &["matrix"]), [4, 3], "the most words in the title first");
        let star = vec![found(2, "Cosmos", true), found(1, "Evening", false)];
        assert_eq!(ranked(star.clone(), &["star"]), [2, 1], "every word whole before beginnings");
        assert_eq!(rank_summaries(star, &["star"]), [(2, true), (1, false)], "each says which");
        let quiet = vec![found(5, "Dusk", true), found(6, "Dawn", true)];
        assert_eq!(ranked(quiet, &["quiet", "city"]), [5, 6], "equals as found");
        // Words of the title are compared folded: "Amélie" has "amelie".
        let amelie = vec![found(7, "Harbor", true), found(8, "Amélie", true)];
        assert_eq!(ranked(amelie, &["AMELIE"]), [8, 7]);
    }

    #[test]
    fn summaries_are_searched_for_words_that_tell_them_apart() {
        assert!(is_long("heist") && is_long("宇宙") && is_long("가족") && is_long("人々"));
        assert!(!is_long("son") && !is_long("宇") && !is_long("2049") && !is_long("١٢٣٤"), "short, or a number");
        // A small library's words all count; a large one's common words don't.
        assert!(!too_common(80, 90) && !too_common(100, 500));
        assert!(too_common(101, 500) && too_common(80_385, 250_040));
        assert!(!too_common(5_000, 250_040));
    }

    #[test]
    fn summaries_match_short_words_whole_and_chinese_where_a_run_begins() {
        let words = |q: &str| Query::parse(q).words;
        let fts = |q: &str, begun: &[&str]| summary_fts(&words(q), &Query::parse(q).written, begun);
        assert_eq!(fts("a star is born", &[]), r#""a" AND "star" AND "is" AND "born""#);
        assert_eq!(fts("a star is born", &["star"]), r#""a" AND "star"* AND "is" AND "born""#);
        assert_eq!(fts("東京 night", &[]), r#""東京"* AND "night""#);
        assert_eq!(fts("가족 night", &[]), r#""가족"* AND "night""#);
        assert_eq!(fts("Ocean's", &[]), r#""ocean" AND "s""#, "split as the index splits");
        assert_eq!(fts("第２次 Cœur", &[]), r#"("第2次"* OR "第２次"*) AND "coeur""#, "as written too");
        // Beside Chinese, Japanese or Korean, Latin words and numbers are begun too, but for single letters.
        let beside = |q: &str| beside_cjk(&words(q)).map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(beside("CIA 요원 007 2 x"), ["cia", "007"]);
        assert!(beside("CIA agent 007").is_empty(), "only beside them");
    }

    #[test]
    fn titles_read_from_slips_come_closest_first() {
        let row = |id, kind, title: &str| ItemRow::test_row(id, kind, title);
        let mut rows =
            vec![row(1, "movie", "The Mother"), row(2, "movie", "The Matrix Reloaded"), row(3, "movie", "The Matrix")];
        rank_items(&mut rows, Query::parse("the matirx").text(), true, 1);
        assert_eq!(rows[0].id, 3);
    }
}
