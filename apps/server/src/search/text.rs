//! Text as search compares it: folded, split into words, and how close two
//! strings are.

use unicode_normalization::UnicodeNormalization;

/// Most words of a query that count; the rest are left out.
pub const MAX_WORDS: usize = 8;

/// Most characters of a search that count, and of a word: a search is
/// typed, and the work done for a word grows with its length squared.
pub const MAX_CHARS: usize = 200;
pub const MAX_WORD_CHARS: usize = 40;

/// The beginning of `input` search looks at (see [`MAX_CHARS`]).
pub fn bounded(input: &str) -> &str {
    input.char_indices().nth(MAX_CHARS).map_or(input, |(at, _)| &input[..at])
}

fn is_apostrophe(c: char) -> bool {
    matches!(c, '\'' | '\u{2019}' | '`')
}

/// `s` as search compares it: lower case, without accents, apostrophes
/// left out ("king's" is "kings"), other punctuation a space, compatibility
/// forms plain ("ᴴᴰ" is "hd"), spaces single.
pub fn fold(s: &str) -> String {
    fold_with(s, true)
}

fn fold_with(s: &str, drop_apostrophes: bool) -> String {
    let mut out = String::with_capacity(s.len());
    let mut space = true;
    for c in s.nfkd() {
        if unicode_normalization::char::is_combining_mark(c) || (drop_apostrophes && is_apostrophe(c)) {
            continue;
        }
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
            space = false;
        } else if !space {
            out.push(' ');
            space = true;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

/// The words of `s`, folded.
pub fn words(s: &str) -> Vec<String> {
    split(&fold(s))
}

/// The words of `s` as the full-text indexes have them, and a search's
/// words are: folded, split at apostrophes too ("o'brien" is "o" and "brien").
pub fn index_words(s: &str) -> Vec<String> {
    split(&fold_with(s, false))
}

/// The words of `s` as the summaries' index splits them: composed (NFKC)
/// rather than folded, as its tokenizer folds them itself the way it folded
/// the summaries (Korean syllables stay whole, "ガ" keeps its mark), and
/// split where it splits, at anything but letters and numbers: marks too,
/// but for the accents it drops from a word ("замо́к" is "замок").
pub fn tokens(s: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    for c in s.nfkc() {
        if is_dropped_accent(c) {
            continue;
        }
        // Letters in squares and circles are symbols to the tokenizer.
        if c.is_alphanumeric()
            && !unicode_normalization::char::is_combining_mark(c)
            && !('\u{1F100}'..='\u{1F1FF}').contains(&c)
        {
            word.push(c);
        } else if !word.is_empty() {
            words.push(std::mem::take(&mut word));
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

/// Whether the summaries' tokenizer (unicode61, `remove_diacritics 2`)
/// drops `c` from a word rather than splitting the word there: the accents
/// a letter can have that NFKC leaves apart where no letter has them
/// composed (Yoruba's "ọ̀", a Russian stress mark).
fn is_dropped_accent(c: char) -> bool {
    matches!(c,
        '\u{0300}'..='\u{0304}' | '\u{0306}'..='\u{030C}' | '\u{030F}' | '\u{0311}' | '\u{031B}'
        | '\u{0323}'..='\u{0328}' | '\u{032D}' | '\u{032E}' | '\u{0330}' | '\u{0331}'
    )
}

fn split(folded: &str) -> Vec<String> {
    folded.split(' ').filter(|w| !w.is_empty()).map(str::to_owned).collect()
}

/// A search as typed: its words, and a year it ends with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    /// As the full-text index has them: split at apostrophes too ("o'brien"
    /// is "o" and "brien"), as its tokenizer splits names.
    pub words: Vec<String>,
    /// "alien 1979": the year narrows the titles found (a year either side
    /// too, as release dates differ), unless no title of those years has
    /// the other words, when it counts as a word.
    pub year: Option<i64>,
    /// The words as typed, for the summaries' index (see [`tokens`]),
    /// without the year.
    pub tokens: Vec<String>,
    /// The search folded (see [`fold`]), without the year.
    text: String,
}

impl Query {
    pub fn parse(input: &str) -> Self {
        let input = bounded(input);
        let mut words = index_words(input);
        words.truncate(MAX_WORDS);
        let year: Option<i64> = match words.as_slice() {
            [.., _, last] if is_year(last) => last.parse().ok(),
            _ => None,
        };
        let mut text = fold(input);
        let mut tokens = tokens(input);
        tokens.truncate(MAX_WORDS);
        if let Some(year) = year {
            words.pop();
            text = text.strip_suffix(&year.to_string()).unwrap_or(&text).trim_end().to_owned();
            if tokens.last().is_some_and(|t| t.parse() == Ok(year)) {
                tokens.pop();
            }
        }
        Query { words, year, tokens, text }
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// The words, a year as a word too.
    pub fn all_words(&self) -> Vec<String> {
        let mut words = self.words.clone();
        words.extend(self.year.map(|y| y.to_string()));
        words
    }

    /// The words as typed, a year as a word too.
    pub fn all_tokens(&self) -> Vec<String> {
        let mut tokens = self.tokens.clone();
        tokens.extend(self.year.map(|y| y.to_string()));
        tokens
    }

    /// The search folded, as names are compared with it, without the year.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The search folded, a year too.
    pub fn all_text(&self) -> String {
        match self.year {
            Some(year) => format!("{} {year}", self.text),
            None => self.text.clone(),
        }
    }
}

fn is_year(word: &str) -> bool {
    word.len() == 4 && (word.starts_with("19") || word.starts_with("20")) && word.bytes().all(|b| b.is_ascii_digit())
}

/// A search as names are found by it as typed: when they have it in them,
/// or every word of it begins one of theirs, in any order.
pub struct Finder {
    folded: String,
    words: Vec<String>,
}

impl Finder {
    pub fn new(search: &str) -> Self {
        let folded = fold(bounded(search));
        let words = split(&folded);
        Finder { folded, words }
    }

    /// Whether `name` is found ("lakeside games" finds "Winter Games - Lakeside
    /// 2020"); nothing is found by an empty search.
    pub fn finds(&self, name: &str) -> bool {
        self.finds_folded(&fold(name))
    }

    /// [`Finder::finds`] for a name folded already (see [`fold`]).
    pub fn finds_folded(&self, name: &str) -> bool {
        if self.words.is_empty() {
            return false;
        }
        name.contains(&self.folded) || self.words.iter().all(|w| name.split(' ').any(|n| n.starts_with(w.as_str())))
    }
}

/// How closely `name` answers a search for `input`, best first: 0 the whole
/// name, 1 its beginning, 2 a word of it onwards, 3 its words in any order.
/// Case, accents and punctuation don't count ("spider-man" is "Spider Man",
/// "captains log" is "Captain's Log").
pub fn match_rank(input: &str, name: &str) -> u8 {
    let (query, name) = (fold(input), fold(name));
    if query.is_empty() {
        3
    } else if name == query {
        0
    } else if name.starts_with(&query) {
        1
    } else if name.contains(&format!(" {query}")) {
        2
    } else {
        3
    }
}

/// How alike `a` and `b` are, from 0 (nothing in common) to 1 (the same):
/// twice the letters they share in order over the letters of both, so a
/// slip or two in a long name keeps it close and a short name with one
/// word in common stays far.
pub fn similarity(a: &str, b: &str) -> f32 {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    // The longest common subsequence, one row at a time.
    let mut row = vec![0u16; b.len() + 1];
    for &ca in &a {
        let mut diagonal = 0;
        for (j, &cb) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = if ca == cb { diagonal + 1 } else { above.max(row[j]) };
            diagonal = above;
        }
    }
    2.0 * f32::from(row[b.len()]) / (a.len() + b.len()) as f32
}

/// [`similarity`] in steps of 5%, higher first when sorted: names this
/// close are equals, and other things decide between them.
pub fn closeness(a: &str, b: &str) -> std::cmp::Reverse<u8> {
    std::cmp::Reverse((similarity(a, b) * 20.0) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folding_leaves_case_accents_apostrophes_and_punctuation_out() {
        assert_eq!(fold("The Captain's Log"), "the captains log");
        assert_eq!(fold("  Élodie — l’été  "), "elodie lete");
        assert_eq!(fold("Spider-Man: Far From Home"), "spider man far from home");
        assert_eq!(fold("UK| ARENA SPORTS ᴴᴰ"), "uk arena sports hd");
        assert_eq!(fold("НОВОЕ КИНО"), "новое кино");
        assert_eq!(words("Unit 4.0"), ["unit", "4", "0"]);
    }

    #[test]
    fn a_year_at_the_end_is_kept_apart_unless_it_is_all_there_is() {
        let q = Query::parse("Alien 1979");
        assert_eq!((q.words.as_slice(), q.year), (&["alien".to_owned()][..], Some(1979)));
        assert_eq!(q.all_words(), ["alien", "1979"]);
        assert_eq!(Query::parse("1917").year, None, "a title that is a year");
        assert_eq!(Query::parse("blade runner 2049 x").year, None, "only at the end");
        assert_eq!(Query::parse("room 1408").year, None, "not a year");
        assert!(Query::parse(" - ").is_empty());
        assert_eq!(Query::parse("a b c d e f g h i j").words.len(), MAX_WORDS);
        assert_eq!((q.text(), q.all_text().as_str()), ("alien", "alien 1979"));
    }

    #[test]
    fn query_words_are_split_at_apostrophes_as_the_index_splits_them() {
        let q = Query::parse("O'Brien");
        assert_eq!((q.words.as_slice(), q.text()), (&["o".to_owned(), "brien".to_owned()][..], "obrien"));
        assert_eq!(Query::parse("l’été").words, ["l", "ete"]);
    }

    #[test]
    fn tokens_keep_letters_as_the_summaries_index_reads_them() {
        // Composed, not folded: its tokenizer folds them as it folded the summaries.
        assert_eq!(tokens("가족 ゴジラ Чёрный Amélie"), ["가족", "ゴジラ", "Чёрный", "Amélie"]);
        // Decomposed input comes back composed ("ガ" typed as "カ" and its mark).
        assert_eq!(tokens("\u{30AB}\u{3099}\u{30F3}\u{30C0}\u{30E0}"), ["ガンダム"]);
        // Split where the tokenizer splits: apostrophes, punctuation, a mark of its own.
        assert_eq!(tokens("Ocean's 11, l’été"), ["Ocean", "s", "11", "l", "été"]);
        assert_eq!(tokens("हिन्दी"), ["ह", "न", "द"]);
        // The accents it drops from a word stay in it: a stress mark, Yoruba's tones.
        assert_eq!(tokens("замо\u{301}к o\u{323}\u{300}re\u{323}\u{301}"), ["замок", "\u{1ECD}r\u{1EB9}"]);
        assert_eq!(tokens("a\u{1F170}b"), ["a", "b"], "a letter in a square is a symbol");
        let q = Query::parse("Stormy island 1984");
        assert_eq!(
            (q.tokens.as_slice(), q.all_tokens()),
            (
                &["Stormy".to_owned(), "island".to_owned()][..],
                vec!["Stormy".to_owned(), "island".to_owned(), "1984".to_owned()]
            )
        );
    }

    #[test]
    fn long_searches_are_cut() {
        let long = "x".repeat(10_000);
        assert_eq!(bounded(&long).len(), MAX_CHARS);
        assert_eq!(bounded("é".repeat(300).as_str()).chars().count(), MAX_CHARS);
        assert_eq!(Query::parse(&long).words[0].len(), MAX_CHARS);
    }

    #[test]
    fn names_are_found_by_the_search_in_them_or_its_words() {
        let games = Finder::new("winter games lakeside 2020");
        assert!(games.finds("Winter Games - Lakeside 2020"));
        assert!(Finder::new("lakeside winter").finds("Winter Games - Lakeside 2020"), "any order");
        assert!(Finder::new("nuit montreal").finds("Une nuit à Montréal"));
        assert!(Finder::new("ames - lake").finds("Winter Games - Lakeside 2020"), "in it as typed");
        assert!(!Finder::new("lakeside 2021").finds("Winter Games - Lakeside 2020"));
        assert!(!Finder::new(" - ").finds("Winter Games - Lakeside 2020"));
    }

    #[test]
    fn whole_names_rank_before_beginnings_and_words() {
        assert_eq!(match_rank("the matrix", "The Matrix"), 0);
        assert_eq!(match_rank("captains log", "The Captain's Log"), 2);
        assert_eq!(match_rank("the captains log", "The Captain's Log"), 0);
        assert_eq!(match_rank("matr", "The Matrix"), 2);
        assert_eq!(match_rank("the mat", "The Matrix Reloaded"), 1);
        assert_eq!(match_rank("reloaded matrix", "The Matrix Reloaded"), 3);
        assert_eq!(match_rank("", "x"), 3);
    }

    #[test]
    fn similarity_counts_letters_in_order() {
        assert_eq!(similarity("matrix", "matrix"), 1.0);
        assert!(similarity("the matirx", "the matrix") > 0.85);
        assert!(similarity("chaptre", "chapter") > 0.8);
        assert!(similarity("heat", "alien") < 0.5);
        assert_eq!(similarity("", ""), 1.0);
        assert_eq!(similarity("abc", ""), 0.0);
        assert!(closeness("the matrix", "the matrix") < closeness("the matirx", "the matrix"));
    }
}
