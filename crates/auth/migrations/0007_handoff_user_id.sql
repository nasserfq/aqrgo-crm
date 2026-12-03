-- Runs with search_path = auth.
-- Handoff codes live only two minutes; store the user_id and mint the real
-- session on redeem instead of keeping a plaintext session token in the table.
DELETE FROM app_handoffs;
ALTER TABLE app_handoffs
    DROP COLUMN session,
    ADD COLUMN user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE;
CREATE INDEX app_handoffs_user_id_idx ON app_handoffs (user_id);
