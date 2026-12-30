//! Deleted accounts, kept outside the database so a backup restore cannot
//! bring them back.
//!
//! Backups are daily dumps kept 14 days. If the server is restored from one,
//! every account deleted after that dump would reappear. So each deletion
//! also appends one line here, in a folder that is not in the dumps, and the
//! app replays the file on start (`Modules::replay_erasures`).
//!
//! A line holds only the account id, when the account was made (in
//! microseconds) and when it was deleted: no email, name or other personal
//! data. The id plus the creation time name one account, so a new account
//! that gets the same id from a restored sequence is never touched. Lines
//! older than [`KEEP_DAYS`] are dropped, since no backup is that old.

use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::Path,
};

use chrono::{DateTime, Utc};

/// Longer than the 14 days backups are kept (deploy/docker-compose.yml).
pub(crate) const KEEP_DAYS: i64 = 30;

/// One deleted account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Erasure {
    pub user_id: i64,
    /// `created_at` of the account, in microseconds since the epoch.
    pub created_micros: i64,
    /// When it was deleted, in seconds since the epoch.
    pub erased_at: i64,
}

impl Erasure {
    fn line(&self) -> String {
        format!(
            "{}\t{}\t{}\n",
            self.user_id, self.created_micros, self.erased_at
        )
    }

    fn parse(line: &str) -> Option<Self> {
        let mut parts = line.split('\t');
        let erasure = Self {
            user_id: parts.next()?.trim().parse().ok()?,
            created_micros: parts.next()?.trim().parse().ok()?,
            erased_at: parts.next()?.trim().parse().ok()?,
        };
        parts.next().is_none().then_some(erasure)
    }
}

/// Appends one deletion and flushes it to disk before returning, so the
/// caller can commit the database deletion knowing the line is kept.
pub(crate) fn append(path: &Path, user_id: i64, created_at: DateTime<Utc>) -> io::Result<()> {
    let erasure = Erasure {
        user_id,
        created_micros: created_at.timestamp_micros(),
        erased_at: Utc::now().timestamp(),
    };
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(erasure.line().as_bytes())?;
    file.sync_all()
}

/// The deletions of the last [`KEEP_DAYS`] days. Rewrites the file without
/// older lines (and without unreadable ones). A missing file is empty.
pub(crate) fn recent(path: &Path, now: DateTime<Utc>) -> io::Result<Vec<Erasure>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let cutoff = now.timestamp() - KEEP_DAYS * 86_400;
    let kept: Vec<Erasure> = text
        .lines()
        .filter_map(Erasure::parse)
        .filter(|e| e.erased_at >= cutoff)
        .collect();
    if kept.len() != text.lines().count() {
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, kept.iter().map(Erasure::line).collect::<String>())?;
        fs::rename(&tmp, path)?;
    }
    Ok(kept)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "unit test")]

    use super::*;

    #[test]
    fn keeps_recent_lines_and_drops_old_and_broken_ones() {
        let path = std::env::temp_dir().join(format!("erasure-log-unit-{}", std::process::id()));
        let now = Utc::now();
        let old = now.timestamp() - (KEEP_DAYS + 1) * 86_400;
        fs::write(&path, format!("7\t100\t{old}\nnot a line\n")).unwrap();
        append(&path, 8, DateTime::from_timestamp_micros(200).unwrap()).unwrap();

        let kept = recent(&path, now).unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!((kept[0].user_id, kept[0].created_micros), (8, 200));
        assert_eq!(fs::read_to_string(&path).unwrap().lines().count(), 1);
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_missing_file_has_nothing_to_replay() {
        let path = std::env::temp_dir().join("erasure-log-does-not-exist");
        assert!(recent(&path, Utc::now()).unwrap().is_empty());
    }
}
