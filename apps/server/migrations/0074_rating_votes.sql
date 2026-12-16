-- How many votes an item's rating stands on, as TMDB counts them, so that
-- search can put a rating of 10 from one voter below one of 8 from
-- thousands (see search/library.rs). NULL when the rating's source counts
-- none (TVmaze, an NFO file, an edit) or the item hasn't been looked up
-- since: such ratings count as before. A metadata refresh fills it.
ALTER TABLE items ADD COLUMN rating_votes INTEGER;
