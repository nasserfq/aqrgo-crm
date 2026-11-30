-- Runs with search_path = whatsapp.
-- The hourly sweep deletes messages older than a week by seen_at.
CREATE INDEX IF NOT EXISTS seen_messages_seen_at_idx ON seen_messages (seen_at);
