-- Runs with search_path = listings.
-- The bot's "latest rows" reply (newest id first) reads this index in order
-- instead of sorting all of the owner's rows to keep five.
CREATE INDEX IF NOT EXISTS listings_owner_recent_idx ON listings (owner_id, id DESC);
