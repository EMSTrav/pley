-- Search finds movies and shows by the words of their tagline and summary,
-- apart from those it finds by their title (see search/library.rs). Their
-- titles are in the index too, so a search may have some words in the
-- title and the rest in the summary ("matrix neo").
--
-- The index keeps only which items have each word (detail = none): no
-- positions, so no phrase queries, which search doesn't ask of it, at a
-- fraction of a full index's size. It keeps no copy of the text either
-- (content = ''): the triggers below give it each item's words, and take
-- them away by rowid (contentless_delete). Only movies and shows with a
-- tagline or summary are in it: episodes' summaries are most of the text
-- and seldom what's searched for.
CREATE VIRTUAL TABLE items_summary_fts USING fts5(
    title, original_title, tagline, summary,
    content = '', contentless_delete = 1, detail = none,
    tokenize = 'unicode61 remove_diacritics 2'
);
INSERT INTO items_summary_fts(rowid, title, original_title, tagline, summary)
    SELECT id, title, original_title, tagline, summary FROM items
    WHERE kind IN ('movie', 'show') AND (tagline IS NOT NULL OR summary IS NOT NULL);

CREATE TRIGGER items_summary_fts_insert AFTER INSERT ON items
WHEN new.kind IN ('movie', 'show') AND (new.tagline IS NOT NULL OR new.summary IS NOT NULL)
BEGIN
    INSERT INTO items_summary_fts(rowid, title, original_title, tagline, summary)
        VALUES (new.id, new.title, new.original_title, new.tagline, new.summary);
END;
CREATE TRIGGER items_summary_fts_delete AFTER DELETE ON items
WHEN old.kind IN ('movie', 'show')
BEGIN
    DELETE FROM items_summary_fts WHERE rowid = old.id;
END;
-- Only when the words change: metadata and the scanner write titles and
-- summaries again as they are.
CREATE TRIGGER items_summary_fts_update AFTER UPDATE OF kind, title, original_title, tagline, summary ON items
WHEN (old.kind IN ('movie', 'show') OR new.kind IN ('movie', 'show'))
    AND (old.kind IS NOT new.kind OR old.title IS NOT new.title OR old.original_title IS NOT new.original_title
         OR old.tagline IS NOT new.tagline OR old.summary IS NOT new.summary)
BEGIN
    DELETE FROM items_summary_fts WHERE rowid = old.id;
    INSERT INTO items_summary_fts(rowid, title, original_title, tagline, summary)
        SELECT new.id, new.title, new.original_title, new.tagline, new.summary
        WHERE new.kind IN ('movie', 'show') AND (new.tagline IS NOT NULL OR new.summary IS NOT NULL);
END;
