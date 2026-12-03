-- Runs with search_path = telegram.
-- Telegram retries webhook deliveries on timeouts or restarts; remember
-- update_ids for a week so the same update is never queued twice.
CREATE TABLE seen_updates (
    update_id BIGINT PRIMARY KEY,
    seen_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX seen_updates_seen_at_idx ON seen_updates (seen_at);
