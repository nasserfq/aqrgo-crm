use std::sync::Arc;

use askama::Template;
use chrono::{DateTime, Utc};
use common::{CurrentUser, OfficeRole};
use rand::RngCore;
use sha2::{Digest, Sha256};
use sqlx::PgPool;

/// How long an invite link works.
pub const INVITE_DAYS: i32 = 7;
/// Most invites an office may have waiting at once.
pub const MAX_PENDING_INVITES: i64 = 20;
/// Most invite emails an office may send in 24 hours, counting re-sends
/// and cancelled invites, so nobody can mail strangers without limit.
pub const MAX_INVITES_PER_DAY: i64 = 30;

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
    #[error("too many invites sent today")]
    TooManyToday,
    #[error("not a member of that office")]
    NotMember,
    #[error("an owner can't leave their own office")]
    OwnerCannotLeave,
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
            TeamsError::NotMember => "لست عضواً في هذا المكتب".into(),
            TeamsError::OwnerCannotLeave => "لا يغادر المالك مكتبه".into(),
            TeamsError::TooManyInvites => {
                format!("لديك {MAX_PENDING_INVITES} دعوة بانتظار القبول، ألغِ بعضها أولاً")
            }
            TeamsError::TooManyToday => {
                format!("أرسلت {MAX_INVITES_PER_DAY} دعوة خلال آخر ٢٤ ساعة، حاول غداً")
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
    #[error("already a member of that office")]
    AlreadyMember,
    #[error("the invite was sent to another email")]
    WrongAccount,
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

impl JoinError {
    pub fn public_message(&self) -> &'static str {
        match self {
            JoinError::InvalidInvite => {
                "رابط الدعوة غير صالح أو انتهت مدته. اطلب دعوة جديدة من مالك المكتب."
            }
            JoinError::AlreadyMember => "أنت عضو في هذا المكتب بالفعل. اختره من قائمة المكاتب.",
            JoinError::WrongAccount => {
                "هذه الدعوة مرسلة إلى بريد آخر. سجّل الخروج ثم ادخل بالبريد الذي وصلته الدعوة."
            }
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

/// The other addresses a person signs in with (such as an Apple relay
/// address), so an invite sent to one of them works. Production asks `auth`.
#[async_trait::async_trait]
pub trait SignInEmails: Send + Sync {
    async fn other_sign_in_emails(&self, user_id: i64) -> Result<Vec<String>, String>;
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
        "دعاك {office_name} للانضمام إلى مكتبه في AQRGO.\n\nافتح هذا الرابط لقبول الدعوة (صالح {INVITE_DAYS} أيام):\n{link}\n\nإذا لم تتوقع هذه الدعوة فتجاهل الرسالة.\n\nYou have been invited to join {office_name} on AQRGO: {link}"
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

fn role_of(s: &str) -> OfficeRole {
    if s == "owner" {
        OfficeRole::Owner
    } else {
        OfficeRole::Agent
    }
}

/// Someone in an office, with their role there.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Member {
    pub user_id: i64,
    pub name: String,
    pub email: String,
    pub role: OfficeRole,
    pub joined_at: DateTime<Utc>,
}

/// An office a person belongs to, for the switcher.
#[derive(Clone, Debug, serde::Serialize)]
pub struct OfficeChoice {
    pub id: i64,
    pub name: String,
    pub role: OfficeRole,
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
    aliases: Option<Arc<dyn SignInEmails>>,
}

impl std::fmt::Debug for TeamsService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TeamsService").finish_non_exhaustive()
    }
}

/// Per-office key for advisory locks.
fn lock_key(office: i64) -> i32 {
    i32::try_from(office % i64::from(i32::MAX)).unwrap_or_default()
}

impl TeamsService {
    pub fn new(pool: PgPool, sender: Arc<dyn InviteSender>) -> Self {
        Self {
            pool,
            sender,
            aliases: None,
        }
    }

    /// Lets invites sent to a person's other sign-in addresses work too.
    pub fn with_sign_in_emails(mut self, aliases: Arc<dyn SignInEmails>) -> Self {
        self.aliases = Some(aliases);
        self
    }

    /// Every address `user` signs in with, lowercase.
    async fn emails_of(&self, user: &CurrentUser) -> Result<Vec<String>, JoinError> {
        let mut emails = vec![user.email.trim().to_lowercase()];
        if let Some(aliases) = &self.aliases {
            let more = aliases.other_sign_in_emails(user.id).await.map_err(|e| {
                tracing::warn!(error = %e, "could not read sign-in emails");
                JoinError::WrongAccount
            })?;
            emails.extend(more.into_iter().map(|e| e.trim().to_lowercase()));
        }
        Ok(emails)
    }

    /// Makes sure `user` has their personal office (id = their user id).
    async fn ensure_personal_office(&self, user: &CurrentUser) -> Result<(), sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        let created = sqlx::query(
            "INSERT INTO teams.offices (id, name) VALUES ($1, $2) ON CONFLICT (id) DO NOTHING",
        )
        .bind(user.id)
        .bind(format!("مكتب {}", user.name))
        .execute(&mut *tx)
        .await?;
        if created.rows_affected() > 0 {
            sqlx::query(
                "INSERT INTO teams.memberships (user_id, office_id, role, name, email)
                 VALUES ($1, $1, 'owner', $2, $3) ON CONFLICT DO NOTHING",
            )
            .bind(user.id)
            .bind(&user.name)
            .bind(&user.email)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await
    }

    /// `user` placed in the office they work in now, with their role there.
    /// The office comes from `current_office` and is checked against their
    /// memberships; without a valid choice it is their personal office.
    pub async fn place(&self, user: CurrentUser) -> Result<CurrentUser, sqlx::Error> {
        let row: Option<(i64, String, String)> = sqlx::query_as(
            "SELECT office_id, role, o.name FROM (
                 SELECT m.office_id, m.role, 0 AS pick
                   FROM teams.memberships m
                   JOIN teams.current_office c
                     ON c.user_id = m.user_id AND c.office_id = m.office_id
                  WHERE m.user_id = $1
                 UNION ALL
                 SELECT office_id, role, 1 FROM teams.memberships
                  WHERE user_id = $1 AND office_id = $1
             ) choices JOIN teams.offices o ON o.id = choices.office_id
             ORDER BY pick LIMIT 1",
        )
        .bind(user.id)
        .fetch_optional(&self.pool)
        .await?;
        match row {
            Some((office, role, name)) => Ok(user
                .in_office(office, role_of(&role))
                .with_office_name(name)),
            None => {
                self.ensure_personal_office(&user).await?;
                let id = user.id;
                let name = format!("مكتب {}", user.name);
                Ok(user.in_office(id, OfficeRole::Owner).with_office_name(name))
            }
        }
    }

    /// Every office `user_id` belongs to, their personal one included.
    pub async fn offices_of(&self, user_id: i64) -> Result<Vec<OfficeChoice>, sqlx::Error> {
        let rows: Vec<(i64, String, String)> = sqlx::query_as(
            "SELECT o.id, o.name, m.role FROM teams.memberships m
               JOIN teams.offices o ON o.id = m.office_id
              WHERE m.user_id = $1 ORDER BY o.id",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|(id, name, role)| OfficeChoice {
                id,
                name,
                role: role_of(&role),
            })
            .collect())
    }

    /// The name of an office.
    pub async fn office_name(&self, office: i64) -> Result<String, sqlx::Error> {
        let name: Option<String> =
            sqlx::query_scalar("SELECT name FROM teams.offices WHERE id = $1")
                .bind(office)
                .fetch_optional(&self.pool)
                .await?;
        Ok(name.unwrap_or_default())
    }

    /// Makes `office` the one `user` works in, if they belong to it.
    pub async fn switch(&self, user: &CurrentUser, office: i64) -> Result<(), TeamsError> {
        let r = sqlx::query(
            "INSERT INTO teams.current_office (user_id, office_id)
             SELECT user_id, office_id FROM teams.memberships WHERE user_id = $1 AND office_id = $2
             ON CONFLICT (user_id) DO UPDATE SET office_id = EXCLUDED.office_id",
        )
        .bind(user.id)
        .bind(office)
        .execute(&self.pool)
        .await?;
        if r.rows_affected() == 0 {
            return Err(TeamsError::NotMember);
        }
        Ok(())
    }

    /// Everyone in `office`: the owner first, then agents by joining date.
    pub async fn members(&self, office: i64) -> Result<Vec<Member>, sqlx::Error> {
        let rows: Vec<(i64, String, String, String, DateTime<Utc>)> = sqlx::query_as(
            "SELECT user_id, name, email, role, joined_at FROM teams.memberships
              WHERE office_id = $1 ORDER BY role = 'agent', joined_at, user_id",
        )
        .bind(office)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|(user_id, name, email, role, joined_at)| Member {
                user_id,
                name,
                email,
                role: role_of(&role),
                joined_at,
            })
            .collect())
    }

    /// Whether anyone works in `office` besides its owner.
    pub async fn has_agents(&self, office: i64) -> Result<bool, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM teams.memberships WHERE office_id = $1 AND role = 'agent')",
        )
        .bind(office)
        .fetch_one(&self.pool)
        .await
    }

    /// Emails an invite to join the office `owner` is working in. Inviting
    /// the same email again replaces the earlier invite (and its link).
    pub async fn invite(&self, owner: &CurrentUser, raw_email: &str) -> Result<(), TeamsError> {
        if !owner.is_owner() {
            return Err(TeamsError::NotOwner);
        }
        let email = normalize_email(raw_email)?;
        if email == owner.email {
            return Err(TeamsError::SelfInvite);
        }
        let office_name = self.office_name(owner.office).await?;
        let token = new_token();
        let mut tx = self.pool.begin().await?;
        // One invite at a time per office, so the count check holds.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext('teams.invites'), $1::int)")
            .bind(lock_key(owner.office))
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
        let sent_today: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM teams.invite_sends
              WHERE office_id = $1 AND sent_at > now() - interval '1 day'",
        )
        .bind(owner.office)
        .fetch_one(&mut *tx)
        .await?;
        if pending >= MAX_PENDING_INVITES {
            return Err(TeamsError::TooManyInvites);
        }
        if sent_today >= MAX_INVITES_PER_DAY {
            return Err(TeamsError::TooManyToday);
        }
        sqlx::query("INSERT INTO teams.invite_sends (office_id) VALUES ($1)")
            .bind(owner.office)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO teams.invites (office_id, email, token_hash, expires_at)
             VALUES ($1, $2, $3, now() + make_interval(days => $4))",
        )
        .bind(owner.office)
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

    /// Cancels one of the office's invites; false if it isn't the office's.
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
            "SELECT i.office_id, o.name AS office_name, i.email
               FROM teams.invites i JOIN teams.offices o ON o.id = i.office_id
              WHERE i.token_hash = $1 AND i.accepted_at IS NULL AND i.expires_at > now()",
        )
        .bind(sha256_hex(token))
        .fetch_optional(&self.pool)
        .await
    }

    /// `user` joins the office that invited them as an agent and starts
    /// working in it. Their other offices stay as they are.
    /// The invite must have been sent to one of their sign-in addresses, so
    /// a forwarded or planted link can't pull someone else into an office.
    pub async fn accept(&self, user: &CurrentUser, token: &str) -> Result<(), JoinError> {
        self.ensure_personal_office(user).await?;
        let emails = self.emails_of(user).await?;
        let mut tx = self.pool.begin().await?;
        // Lock the office before the invite, in the same order as an account
        // deletion does (see `lock_office_tx`), so the two wait for each
        // other instead of deadlocking. A deleted office ends the invite.
        let office_alive: Option<i64> = sqlx::query_scalar(
            "SELECT o.id FROM teams.offices o JOIN teams.invites i ON i.office_id = o.id
              WHERE i.token_hash = $1 FOR KEY SHARE OF o",
        )
        .bind(sha256_hex(token))
        .fetch_optional(&mut *tx)
        .await?;
        if office_alive.is_none() {
            return Err(JoinError::InvalidInvite);
        }
        let invite: Option<(i64, i64, String)> = sqlx::query_as(
            "SELECT id, office_id, email FROM teams.invites
              WHERE token_hash = $1 AND accepted_at IS NULL AND expires_at > now()
              FOR UPDATE",
        )
        .bind(sha256_hex(token))
        .fetch_optional(&mut *tx)
        .await?;
        let Some((invite_id, office, invited)) = invite else {
            return Err(JoinError::InvalidInvite);
        };
        if !emails.contains(&invited) {
            return Err(JoinError::WrongAccount);
        }
        let inserted = sqlx::query(
            "INSERT INTO teams.memberships (user_id, office_id, role, name, email)
             VALUES ($1, $2, 'agent', $3, $4) ON CONFLICT DO NOTHING",
        )
        .bind(user.id)
        .bind(office)
        .bind(&user.name)
        .bind(&user.email)
        .execute(&mut *tx)
        .await
        .map_err(|e| match &e {
            // The office was deleted with its owner's account meanwhile.
            sqlx::Error::Database(d) if d.is_foreign_key_violation() => JoinError::InvalidInvite,
            _ => JoinError::Db(e),
        })?;
        if inserted.rows_affected() == 0 {
            return Err(JoinError::AlreadyMember);
        }
        sqlx::query("UPDATE teams.invites SET accepted_at = now() WHERE id = $1")
            .bind(invite_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO teams.current_office (user_id, office_id) VALUES ($1, $2)
             ON CONFLICT (user_id) DO UPDATE SET office_id = EXCLUDED.office_id",
        )
        .bind(user.id)
        .bind(office)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// An agent leaves the office they are working in now.
    pub async fn leave(&self, agent: &CurrentUser) -> Result<(), TeamsError> {
        if agent.is_owner() {
            return Err(TeamsError::OwnerCannotLeave);
        }
        sqlx::query(
            "DELETE FROM teams.memberships WHERE user_id = $1 AND office_id = $2 AND role = 'agent'",
        )
        .bind(agent.id)
        .bind(agent.office)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// The owner removes an agent from their office; false if they aren't one.
    pub async fn remove(&self, owner: &CurrentUser, agent_id: i64) -> Result<bool, TeamsError> {
        if !owner.is_owner() {
            return Err(TeamsError::NotOwner);
        }
        let r = sqlx::query(
            "DELETE FROM teams.memberships WHERE user_id = $1 AND office_id = $2 AND role = 'agent'",
        )
        .bind(agent_id)
        .bind(owner.office)
        .execute(&self.pool)
        .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Retention sweep: an invite holds the invited person's email, so it
    /// goes 30 days after it was accepted or ran out.
    pub async fn cleanup(&self) -> Result<(), sqlx::Error> {
        sqlx::query(
            "DELETE FROM teams.invites
              WHERE expires_at < now() - interval '30 days'
                 OR accepted_at < now() - interval '30 days'",
        )
        .execute(&self.pool)
        .await?;
        sqlx::query("DELETE FROM teams.invite_sends WHERE sent_at < now() - interval '1 day'")
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Locks the person's personal office inside the deletion's transaction
    /// and says whether it has agents. Holding the lock until commit makes an
    /// invite accepted at the same moment wait, so it can't slip in between
    /// the check and the delete (and then lose its new member's rows).
    pub async fn lock_office_tx(
        conn: &mut sqlx::PgConnection,
        office: i64,
    ) -> Result<bool, sqlx::Error> {
        sqlx::query("SELECT id FROM teams.offices WHERE id = $1 FOR UPDATE")
            .bind(office)
            .fetch_optional(&mut *conn)
            .await?;
        sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM teams.memberships WHERE office_id = $1 AND role = 'agent')",
        )
        .bind(office)
        .fetch_one(&mut *conn)
        .await
    }

    /// Forgets a person whose account is being deleted: their memberships,
    /// and their personal office with its invites. The caller makes sure
    /// that office has no agents first.
    pub async fn forget_user_tx(
        conn: &mut sqlx::PgConnection,
        user_id: i64,
    ) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM teams.current_office WHERE user_id = $1")
            .bind(user_id)
            .execute(&mut *conn)
            .await?;
        sqlx::query("DELETE FROM teams.memberships WHERE user_id = $1")
            .bind(user_id)
            .execute(&mut *conn)
            .await?;
        // Cascades to the office's memberships, invites and current choices.
        sqlx::query("DELETE FROM teams.offices WHERE id = $1")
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
