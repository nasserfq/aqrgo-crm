use std::sync::Arc;

use askama::Template;
use chrono::{DateTime, Utc};
use common::CurrentUser;
use rand::RngCore;
use sha2::{Digest, Sha256};
use sqlx::PgPool;

/// How long an invite link works.
pub const INVITE_DAYS: i32 = 7;
/// Most invites an office may have waiting at once.
pub const MAX_PENDING_INVITES: i64 = 20;

#[derive(Debug, thiserror::Error)]
pub enum TeamsError {
    #[error("only the office owner can do this")]
    NotOwner,
    #[error("invalid email")]
    InvalidEmail,
    #[error("can't invite yourself")]
    SelfInvite,
    #[error("too many pending invites")]
    TooManyInvites,
    #[error("sending the invite failed: {0}")]
    Send(String),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

impl TeamsError {
    /// Arabic text safe to show the person.
    pub fn public_message(&self) -> String {
        match self {
            TeamsError::NotOwner => "هذا لمالك المكتب فقط".into(),
            TeamsError::InvalidEmail => "اكتب بريداً إلكترونياً صحيحاً".into(),
            TeamsError::SelfInvite => "هذا بريدك أنت، اكتب بريد الوسيط".into(),
            TeamsError::TooManyInvites => {
                format!("لديك {MAX_PENDING_INVITES} دعوة بانتظار القبول، ألغِ بعضها أولاً")
            }
            TeamsError::Send(_) | TeamsError::Db(_) => "حدث خطأ، حاول مرة أخرى".into(),
        }
    }
}

/// Why an invite could not be accepted.
#[derive(Debug, thiserror::Error)]
pub enum JoinError {
    #[error("the invite is unknown, used or expired")]
    InvalidInvite,
    #[error("already an agent in another office")]
    AlreadyInAnOffice,
    #[error("their own office has agents")]
    OwnOfficeHasAgents,
    #[error("the invite is to their own office")]
    OwnOffice,
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

impl JoinError {
    pub fn public_message(&self) -> &'static str {
        match self {
            JoinError::InvalidInvite => {
                "رابط الدعوة غير صالح أو انتهت مدته. اطلب دعوة جديدة من مالك المكتب."
            }
            JoinError::AlreadyInAnOffice => {
                "أنت وسيط في مكتب آخر. غادره أولاً من صفحة الفريق ثم افتح الدعوة مرة أخرى."
            }
            JoinError::OwnOfficeHasAgents => {
                "في مكتبك وسطاء. أزلهم أولاً من صفحة الفريق ثم افتح الدعوة مرة أخرى."
            }
            JoinError::OwnOffice => "هذه دعوة إلى مكتبك أنت.",
            JoinError::Db(_) => "حدث خطأ، حاول مرة أخرى",
        }
    }
}

/// Delivers invite emails. Production uses [`MailerInviteSender`] (a background job).
#[async_trait::async_trait]
pub trait InviteSender: Send + Sync {
    /// `token` goes in the link `<public_url>/join/<token>`.
    async fn send_invite(&self, to: &str, office_name: &str, token: &str) -> Result<(), String>;
}

/// Queues the invite email on the mailer's background job.
#[derive(Debug)]
pub struct MailerInviteSender {
    pub mailer: mailer::Mailer,
    /// Public site address, for the link and logo in the email.
    pub public_url: String,
}

#[async_trait::async_trait]
impl InviteSender for MailerInviteSender {
    async fn send_invite(&self, to: &str, office_name: &str, token: &str) -> Result<(), String> {
        self.mailer
            .queue(&invite_email(to, office_name, token, &self.public_url))
            .await
            .map_err(|e| e.to_string())
    }
}

#[derive(Template)]
#[template(path = "email_invite.html")]
struct InviteEmailHtml<'a> {
    office_name: &'a str,
    link: &'a str,
    days: i32,
    public_url: &'a str,
}

/// The branded invite email: Arabic RTL HTML plus a plain-text fallback.
pub fn invite_email(to: &str, office_name: &str, token: &str, public_url: &str) -> mailer::Email {
    let public_url = public_url.trim_end_matches('/');
    let link = format!("{public_url}/join/{token}");
    let text = format!(
        "دعاك {office_name} للانضمام إلى فريقه في AQRGO CRM.\n\nافتح هذا الرابط لقبول الدعوة (صالح {INVITE_DAYS} أيام):\n{link}\n\nإذا لم تتوقع هذه الدعوة فتجاهل الرسالة.\n\nYou have been invited to join {office_name} on AQRGO CRM: {link}"
    );
    let html = InviteEmailHtml {
        office_name,
        link: &link,
        days: INVITE_DAYS,
        public_url,
    }
    .render()
    .ok();
    mailer::Email {
        to: to.to_string(),
        subject: format!("دعوة للانضمام إلى {office_name}"),
        text,
        html,
    }
}

/// An agent in an office.
#[derive(Clone, Debug, sqlx::FromRow, serde::Serialize)]
pub struct Member {
    pub user_id: i64,
    pub name: String,
    pub email: String,
    pub joined_at: DateTime<Utc>,
}

/// An invite waiting to be accepted, as the owner sees it.
#[derive(Clone, Debug, sqlx::FromRow, serde::Serialize)]
pub struct PendingInvite {
    pub id: i64,
    pub email: String,
    pub expires_at: DateTime<Utc>,
}

/// What an invite link offers, shown before accepting.
#[derive(Clone, Debug, sqlx::FromRow)]
pub struct Invite {
    pub office_id: i64,
    pub office_name: String,
    pub email: String,
}

fn sha256_hex(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

fn new_token() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

fn normalize_email(raw: &str) -> Result<String, TeamsError> {
    let e = raw.trim().to_lowercase();
    let valid = e.len() <= 254
        && !e.chars().any(char::is_whitespace)
        && e.split_once('@').is_some_and(|(local, domain)| {
            !local.is_empty()
                && domain.contains('.')
                && !domain.starts_with('.')
                && !domain.ends_with('.')
        });
    if valid {
        Ok(e)
    } else {
        Err(TeamsError::InvalidEmail)
    }
}

/// The only way other modules read or change offices and their members.
#[derive(Clone)]
pub struct TeamsService {
    pool: PgPool,
    sender: Arc<dyn InviteSender>,
}

impl std::fmt::Debug for TeamsService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TeamsService").finish_non_exhaustive()
    }
}

impl TeamsService {
    pub fn new(pool: PgPool, sender: Arc<dyn InviteSender>) -> Self {
        Self { pool, sender }
    }

    /// The office `user`'s id works in: the office they joined, or their own.
    pub async fn office_of(&self, user_id: i64) -> Result<i64, sqlx::Error> {
        let office: Option<i64> =
            sqlx::query_scalar("SELECT office_id FROM teams.members WHERE user_id = $1")
                .bind(user_id)
                .fetch_optional(&self.pool)
                .await?;
        Ok(office.unwrap_or(user_id))
    }

    /// `user` with their office and role filled in.
    pub async fn place(&self, user: CurrentUser) -> Result<CurrentUser, sqlx::Error> {
        let office = self.office_of(user.id).await?;
        Ok(user.in_office(office))
    }

    /// The name of the office an agent works in ("" for one's own office).
    pub async fn office_name(&self, user_id: i64) -> Result<String, sqlx::Error> {
        let name: Option<String> =
            sqlx::query_scalar("SELECT office_name FROM teams.members WHERE user_id = $1")
                .bind(user_id)
                .fetch_optional(&self.pool)
                .await?;
        Ok(name.unwrap_or_default())
    }

    /// The agents in `office`, earliest first (the owner is not listed).
    pub async fn members(&self, office: i64) -> Result<Vec<Member>, sqlx::Error> {
        sqlx::query_as(
            "SELECT user_id, name, email, joined_at FROM teams.members
              WHERE office_id = $1 ORDER BY joined_at, user_id",
        )
        .bind(office)
        .fetch_all(&self.pool)
        .await
    }

    /// Whether anyone works in `office` besides its owner.
    pub async fn has_agents(&self, office: i64) -> Result<bool, sqlx::Error> {
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM teams.members WHERE office_id = $1)")
            .bind(office)
            .fetch_one(&self.pool)
            .await
    }

    /// Emails an invite to join `owner`'s office. Inviting the same email
    /// again replaces the earlier invite (and its link).
    pub async fn invite(&self, owner: &CurrentUser, raw_email: &str) -> Result<(), TeamsError> {
        if !owner.is_owner() {
            return Err(TeamsError::NotOwner);
        }
        let email = normalize_email(raw_email)?;
        if email == owner.email {
            return Err(TeamsError::SelfInvite);
        }
        let office_name = format!("مكتب {}", owner.name);
        let token = new_token();
        let mut tx = self.pool.begin().await?;
        // One invite at a time per office, so the count check holds.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext('teams.invites'), $1::int)")
            .bind(i32::try_from(owner.office % i64::from(i32::MAX)).unwrap_or_default())
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "DELETE FROM teams.invites WHERE office_id = $1 AND email = $2 AND accepted_at IS NULL",
        )
        .bind(owner.office)
        .bind(&email)
        .execute(&mut *tx)
        .await?;
        let pending: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM teams.invites
              WHERE office_id = $1 AND accepted_at IS NULL AND expires_at > now()",
        )
        .bind(owner.office)
        .fetch_one(&mut *tx)
        .await?;
        if pending >= MAX_PENDING_INVITES {
            return Err(TeamsError::TooManyInvites);
        }
        sqlx::query(
            "INSERT INTO teams.invites (office_id, office_name, email, token_hash, expires_at)
             VALUES ($1, $2, $3, $4, now() + make_interval(days => $5))",
        )
        .bind(owner.office)
        .bind(&office_name)
        .bind(&email)
        .bind(sha256_hex(&token))
        .bind(INVITE_DAYS)
        .execute(&mut *tx)
        .await?;
        self.sender
            .send_invite(&email, &office_name, &token)
            .await
            .map_err(TeamsError::Send)?;
        tx.commit().await?;
        Ok(())
    }

    /// Invites to `office` that are still waiting, newest first.
    pub async fn pending_invites(&self, office: i64) -> Result<Vec<PendingInvite>, sqlx::Error> {
        sqlx::query_as(
            "SELECT id, email, expires_at FROM teams.invites
              WHERE office_id = $1 AND accepted_at IS NULL AND expires_at > now()
              ORDER BY created_at DESC, id DESC",
        )
        .bind(office)
        .fetch_all(&self.pool)
        .await
    }

    /// Cancels one of `owner`'s invites; false if it isn't theirs.
    pub async fn cancel_invite(&self, owner: &CurrentUser, id: i64) -> Result<bool, TeamsError> {
        if !owner.is_owner() {
            return Err(TeamsError::NotOwner);
        }
        let r = sqlx::query(
            "DELETE FROM teams.invites WHERE id = $1 AND office_id = $2 AND accepted_at IS NULL",
        )
        .bind(id)
        .bind(owner.office)
        .execute(&self.pool)
        .await?;
        Ok(r.rows_affected() > 0)
    }

    /// The invite behind a link, if it can still be accepted.
    pub async fn invite_for(&self, token: &str) -> Result<Option<Invite>, sqlx::Error> {
        sqlx::query_as(
            "SELECT office_id, office_name, email FROM teams.invites
              WHERE token_hash = $1 AND accepted_at IS NULL AND expires_at > now()",
        )
        .bind(sha256_hex(token))
        .fetch_optional(&self.pool)
        .await
    }

    /// `user` joins the office that invited them. Their own office and its
    /// rows stay as they were and come back if they leave.
    pub async fn accept(&self, user: &CurrentUser, token: &str) -> Result<(), JoinError> {
        let mut tx = self.pool.begin().await?;
        let invite: Option<(i64, i64, String)> = sqlx::query_as(
            "SELECT id, office_id, office_name FROM teams.invites
              WHERE token_hash = $1 AND accepted_at IS NULL AND expires_at > now()
              FOR UPDATE",
        )
        .bind(sha256_hex(token))
        .fetch_optional(&mut *tx)
        .await?;
        let Some((invite_id, office, office_name)) = invite else {
            return Err(JoinError::InvalidInvite);
        };
        if office == user.id {
            return Err(JoinError::OwnOffice);
        }
        let in_office: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM teams.members WHERE user_id = $1)")
                .bind(user.id)
                .fetch_one(&mut *tx)
                .await?;
        if in_office {
            return Err(JoinError::AlreadyInAnOffice);
        }
        let has_agents: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM teams.members WHERE office_id = $1)")
                .bind(user.id)
                .fetch_one(&mut *tx)
                .await?;
        if has_agents {
            return Err(JoinError::OwnOfficeHasAgents);
        }
        // The office's owner may not itself be an agent somewhere else
        // (offices don't nest); if they are, the link no longer works.
        let owner_is_agent: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM teams.members WHERE user_id = $1)")
                .bind(office)
                .fetch_one(&mut *tx)
                .await?;
        if owner_is_agent {
            return Err(JoinError::InvalidInvite);
        }
        sqlx::query("UPDATE teams.invites SET accepted_at = now() WHERE id = $1")
            .bind(invite_id)
            .execute(&mut *tx)
            .await?;
        let inserted = sqlx::query(
            "INSERT INTO teams.members (user_id, office_id, office_name, name, email)
             VALUES ($1, $2, $3, $4, $5) ON CONFLICT (user_id) DO NOTHING",
        )
        .bind(user.id)
        .bind(office)
        .bind(&office_name)
        .bind(&user.name)
        .bind(&user.email)
        .execute(&mut *tx)
        .await?;
        if inserted.rows_affected() == 0 {
            return Err(JoinError::AlreadyInAnOffice);
        }
        // Their own pending invites would let others join an office no one runs.
        sqlx::query("DELETE FROM teams.invites WHERE office_id = $1 AND accepted_at IS NULL")
            .bind(user.id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// An agent leaves the office they work in and goes back to their own.
    pub async fn leave(&self, agent: &CurrentUser) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM teams.members WHERE user_id = $1")
            .bind(agent.id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// The owner removes an agent; false if they aren't in the owner's office.
    pub async fn remove(&self, owner: &CurrentUser, agent_id: i64) -> Result<bool, TeamsError> {
        if !owner.is_owner() {
            return Err(TeamsError::NotOwner);
        }
        let r = sqlx::query("DELETE FROM teams.members WHERE user_id = $1 AND office_id = $2")
            .bind(agent_id)
            .bind(owner.office)
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Forgets a person whose account is being deleted: their membership and
    /// their office's invites. The caller makes sure their office has no agents.
    pub async fn forget_user_tx(
        conn: &mut sqlx::PgConnection,
        user_id: i64,
    ) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM teams.members WHERE user_id = $1")
            .bind(user_id)
            .execute(&mut *conn)
            .await?;
        sqlx::query("DELETE FROM teams.invites WHERE office_id = $1")
            .bind(user_id)
            .execute(&mut *conn)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emails_are_trimmed_lowercased_and_checked() {
        assert_eq!(normalize_email(" A@B.sa ").unwrap(), "a@b.sa");
        for bad in ["", "a", "a@b", "@b.sa", "a b@c.sa", "a@.sa"] {
            assert!(normalize_email(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn invite_email_links_to_the_join_page() {
        let e = invite_email("a@b.sa", "مكتب أبو فهد", "tok", "https://aqrgo.com/");
        assert!(e.text.contains("https://aqrgo.com/join/tok"));
        assert!(e.subject.contains("مكتب أبو فهد"));
        assert!(e
            .html
            .unwrap_or_default()
            .contains("https://aqrgo.com/join/tok"));
    }
}
