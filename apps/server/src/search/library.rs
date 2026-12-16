//! Titles and people: found through the full-text indexes of the database
//! (`items_fts`, `people_fts`, and `items_summary_fts` for movies' and
//! shows' taglines and summaries), with the words of the first two and the
//! pieces of every title and name kept in memory (an [`Index`]).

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
/// searched: "the" and "his" are in nearly every one.
const SUMMARY_WORD: usize = 4;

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
/// [`fuzzy::read`]). When that finds nothing, titles alike enough are
/// found. Movies and shows whose tagline or summary has the words come
/// after the titles (see [`matching_summaries`]), but before titles that
/// are guesses, when the summary has every word whole (see [`arrange`]).
pub async fn items(db: &Db, user_id: i64, input: &str, limit: i64) -> sqlx::Result<Vec<ItemRow>> {
    let query = Query::parse(input);
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let index = db.search.get(db).await;
    let (mut words, mut year) = (query.words.clone(), query.year);
    let mut reading = fuzzy::read(&words, &index.titles);
    let mut ids = matching_items(db, user_id, &reading, year).await?;
    if ids.is_empty() && year.is_some() {
        // No title of that year: the year is part of the title ("2001: …", "Blade Runner 2049").
        (words, year) = (query.all_words(), None);
        reading = fuzzy::read(&words, &index.titles);
        ids = matching_items(db, user_id, &reading, None).await?;
    }
    let mut rows = catalog::items_by_ids(db, user_id, &ids).await?;
    let mut found_alike = false;
    if rows.is_empty() {
        let near = alike(&index, |held| &held.title_pieces, query.all_text()).await?;
        rows = catalog::items_by_ids(db, user_id, &near[..near.len().min(CANDIDATES as usize)]).await?;
        found_alike = true;
    }
    // Titles found only by words read as others, or alike to the search, are guesses.
    let (titles, guessed): (Vec<ItemRow>, Vec<ItemRow>) = if found_alike {
        (Vec::new(), rows)
    } else if reading.corrected {
        let typed = matching_items(db, user_id, &Reading::as_typed(&words), year).await?;
        rows.into_iter().partition(|r| typed.contains(&r.id))
    } else {
        (rows, Vec::new())
    };
    let limit = limit.max(0) as usize;
    // A year read as a word is part of the title typed.
    let text = if year.is_none() && query.year.is_some() { query.all_text() } else { query.text().to_owned() };
    let mut found = Found { titles, guessed, whole: Vec::new(), partly: Vec::new() };
    rank_items(&mut found.titles, &text, false, limit);
    // Summaries only fill the room titles leave.
    if found.titles.len() < limit {
        // As titles: the year narrows them, unless none of those years has the words.
        let mut about = matching_summaries(db, user_id, &query.words, query.year).await?;
        if about.is_empty() && query.year.is_some() {
            about = matching_summaries(db, user_id, &query.all_words(), None).await?;
        }
        let taken = |id: i64| found.titles.iter().chain(&found.guessed).any(|r| r.id == id);
        about.retain(|&(id, _)| !taken(id));
        let whole: std::collections::HashSet<i64> = about.iter().filter(|a| a.1).map(|a| a.0).collect();
        let ids: Vec<i64> = about.iter().map(|a| a.0).collect();
        (found.whole, found.partly) =
            catalog::items_by_ids(db, user_id, &ids).await?.into_iter().partition(|r| whole.contains(&r.id));
    }
    Ok(arrange(found, &text, limit))
}

/// What a search found, before it's put in order.
struct Found {
    /// Titles with every word as typed.
    titles: Vec<ItemRow>,
    /// Titles found only by words read as others, or alike to the search.
    guessed: Vec<ItemRow>,
    /// Summaries with every word whole, the best first.
    whole: Vec<ItemRow>,
    /// Summaries with words only beginning some of theirs, the best first.
    partly: Vec<ItemRow>,
}

/// The `limit` best of `found`, in the order search shows them: titles as
/// typed (ranked already), then summaries with every word whole, then the
/// titles guessed, then the other summaries, each by kind. A word that is
/// whole in a summary was meant as typed, and the titles read from it as
/// another word are guesses ("heist" read as "hoist"); a slip is seldom a
/// word of any summary ("matirx"), so titles read from slips keep their
/// place. A list cut short keeps the best.
fn arrange(found: Found, text: &str, limit: usize) -> Vec<ItemRow> {
    let Found { mut titles, mut guessed, whole, partly } = found;
    titles.truncate(limit);
    fill(&mut titles, whole, limit);
    rank_items(&mut guessed, text, true, limit.saturating_sub(titles.len()));
    titles.extend(guessed);
    fill(&mut titles, partly, limit);
    titles
}

/// Adds `more` (the best first) to `rows` as far as `limit`, by kind among
/// themselves, as titles come.
fn fill(rows: &mut Vec<ItemRow>, mut more: Vec<ItemRow>, limit: usize) {
    more.truncate(limit.saturating_sub(rows.len()));
    // Stable: the best first in each kind.
    more.sort_by_key(|r| search_order(&r.kind));
    rows.extend(more);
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

/// Movies and shows whose tagline, summary and title have every one of
/// `words` as typed between them (`items_summary_fts`), the closest first
/// (see [`rank_summaries`]). Only for a search with a word of
/// [`SUMMARY_WORD`] letters or more, or of two in Chinese, Japanese or
/// Korean, whose words are short: shorter ones are in nearly every
/// summary. Never words read as others: those are the titles' words.
async fn matching_summaries(
    db: &Db,
    user_id: i64,
    words: &[String],
    year: Option<i64>,
) -> sqlx::Result<Vec<(i64, bool)>> {
    let long = |w: &String| {
        let letters = w.chars().count();
        !w.chars().all(|c| c.is_ascii_digit()) && (letters >= SUMMARY_WORD || (letters >= 2 && w.chars().all(is_cjk)))
    };
    let Some(fts) = Reading::as_typed(words).fts().filter(|_| words.iter().any(long)) else {
        return Ok(Vec::new());
    };
    let years = if year.is_some() { "AND i.year BETWEEN ? AND ?" } else { "" };
    let sql = format!(
        "{ME_CTE} SELECT i.id, i.title, i.original_title, i.tagline, i.summary
         FROM items_summary_fts f JOIN items i ON i.id = f.rowid
             LEFT JOIN items p ON p.id = i.parent_id LEFT JOIN items gp ON gp.id = i.grandparent_id
         WHERE items_summary_fts MATCH ? AND {VISIBLE} {years}
         ORDER BY i.rating DESC, i.sort_title LIMIT ?"
    );
    let mut q = sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(user_id).bind(fts);
    if let Some(year) = year {
        q = q.bind(year - 1).bind(year + 1);
    }
    let found: Vec<Described> = unless_unreadable(q.bind(CANDIDATES).fetch_all(&db.read).await)?;
    Ok(rank_summaries(found, words))
}

/// An item found by its summary: id, title, original title, tagline, summary.
type Described = (i64, String, Option<String>, Option<String>, Option<String>);

/// The ids of `found` (the best rated first), the closest to `words` first,
/// with whether it has every word whole:
/// the index keeps only which items have a word, so it can't rank them.
/// Those with the most of the words in their title first ("matrix neo"
/// finds The Matrix before a film about it), then those with every word
/// whole, not only the beginning of one ("star", not "starring"), then the
/// best rated.
fn rank_summaries(found: Vec<Described>, words: &[String]) -> Vec<(i64, bool)> {
    let mut ranked: Vec<(std::cmp::Reverse<usize>, bool, i64)> = found
        .into_iter()
        .map(|(id, title, original, tagline, summary)| {
            let titled: Vec<String> = [Some(title), original].iter().flatten().flat_map(|t| index_words(t)).collect();
            let in_title = words.iter().filter(|w| titled.iter().any(|t| t.starts_with(w.as_str()))).count();
            let all: std::collections::HashSet<String> =
                titled.into_iter().chain([tagline, summary].iter().flatten().flat_map(|t| index_words(t))).collect();
            let whole = words.iter().all(|w| all.contains(w));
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
        | '\u{3040}'..='\u{30FF}' // Hiragana, Katakana
        | '\u{3130}'..='\u{318F}' // Hangul compatibility Jamo
        | '\u{3400}'..='\u{4DBF}' // CJK Extension A
        | '\u{4E00}'..='\u{9FFF}' // CJK Unified Ideographs
        | '\u{AC00}'..='\u{D7AF}' // Hangul syllables
        | '\u{F900}'..='\u{FAFF}' // CJK compatibility ideographs
        | '\u{20000}'..='\u{2FA1F}' // CJK Extensions B onwards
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
    let reading = fuzzy::read(&query.all_words(), &index.names);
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
    fn whole_summaries_come_before_guesses_and_after_titles() {
        let row = |id, kind, title: &str| ItemRow::test_row(id, kind, title);
        let ids = |rows: &[ItemRow]| rows.iter().map(|r| r.id).collect::<Vec<i64>>();
        let found = || Found {
            // Ranked already, as search shows them.
            titles: vec![row(1, "movie", "Heist"), row(2, "episode", "Heist")],
            guessed: vec![row(5, "movie", "Hoist")],
            whole: vec![row(3, "show", "Coast"), row(4, "movie", "Harbor")],
            partly: vec![row(6, "movie", "Lighthouse")],
        };
        // Titles, summaries with every word whole (by kind), guesses, the rest.
        assert_eq!(ids(&arrange(found(), "heist", 10)), [1, 2, 4, 3, 5, 6]);
        // A list cut short keeps the best.
        assert_eq!(ids(&arrange(found(), "heist", 5)), [1, 2, 4, 3, 5]);
        assert_eq!(ids(&arrange(found(), "heist", 3)), [1, 2, 3]);
        assert_eq!(ids(&arrange(found(), "heist", 1)), [1]);
    }

    #[test]
    fn summaries_with_the_words_in_their_title_or_whole_come_first() {
        let found = |id, title: &str, summary: &str| (id, title.to_owned(), None, None, Some(summary.to_owned()));
        let words = |q: &str| Query::parse(q).words;
        // As found: the best rated first. Title search found those with
        // every word in their title already.
        let matrix =
            vec![found(3, "Tokyo Nights", "Neo walks the matrix of a city."), found(4, "The Matrix", "Neo learns.")];
        assert_eq!(
            rank_summaries(matrix, &words("matrix neo")),
            [(4, true), (3, true)],
            "the most words in the title first"
        );
        let star = vec![found(1, "Evening", "Two friends starring in a play."), found(2, "Cosmos", "A star is born.")];
        assert_eq!(
            rank_summaries(star, &words("star")),
            [(2, true), (1, false)],
            "a word whole before the beginning of one"
        );
        let quiet = vec![found(5, "Dusk", "A quiet city at night."), found(6, "Dawn", "Another quiet city.")];
        assert_eq!(rank_summaries(quiet, &words("quiet city")), [(5, true), (6, true)], "equals as found");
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
