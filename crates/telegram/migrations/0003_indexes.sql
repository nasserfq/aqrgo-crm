-- Runs with search_path = telegram.
-- Hourly sweep of week-old drafts, and account deletion by owner.
CREATE INDEX IF NOT EXISTS drafts_created_idx ON drafts (created_at);
CREATE INDEX IF NOT EXISTS drafts_owner_idx ON drafts (owner_id);
-- Every deleted draft cascades to chat_state by draft_id.
CREATE INDEX IF NOT EXISTS chat_state_draft_idx ON chat_state (draft_id);
