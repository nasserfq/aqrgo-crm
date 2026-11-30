-- Runs with search_path = auth.
-- Deleting a user cascades to these tables by user_id; without an index each
-- cascade reads the whole table (sessions grows with every sign-in).
CREATE INDEX IF NOT EXISTS sessions_user_idx ON sessions (user_id);
CREATE INDEX IF NOT EXISTS telegram_link_tokens_user_idx ON telegram_link_tokens (user_id);
