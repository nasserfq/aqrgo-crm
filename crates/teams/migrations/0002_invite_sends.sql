-- One row per invite email sent, so re-inviting or cancelling can't get
-- past the daily sending limit. Holds no personal data; swept after a day.
CREATE TABLE invite_sends (
    office_id  BIGINT NOT NULL REFERENCES offices (id) ON DELETE CASCADE,
    sent_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX invite_sends_office_idx ON invite_sends (office_id, sent_at);
