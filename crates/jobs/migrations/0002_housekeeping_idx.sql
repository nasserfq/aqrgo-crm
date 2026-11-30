-- Runs with search_path = jobs.
-- Housekeeping looks for stuck running jobs and deletes week-old finished
-- ones; both would otherwise read the whole queue, which keeps a week of jobs.
CREATE INDEX IF NOT EXISTS jobs_running_idx ON jobs (locked_at) WHERE status = 'running';
CREATE INDEX IF NOT EXISTS jobs_finished_idx ON jobs (updated_at) WHERE status IN ('done', 'failed');
