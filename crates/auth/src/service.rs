use askama::Template;
use chrono::{DateTime, Utc};
use std::sync::Arc;

use common::CurrentUser;
use rand::{distributions::Alphanumeric, Rng};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use subtle::ConstantTimeEq;

const CODE_TTL_MINUTES: i32 = 10;
const MAX_ATTEMPTS: i32 = 5;
const MAX_CODES_PER_HOUR: i64 = 5;
/// Wrong codes allowed per email in 24 hours, across all its codes. Past this
/// no codes are sent or accepted for that email until the day rolls over.
const MAX_FAILURES_PER_DAY: i64 = 20;
/// Sessions renew on use, so this is how long one may sit unused.
pub const SESSION_DAYS: i32 = 365;
const LINK_MINUTES: i32 = 15;

/// A chat app a user can link one account of, to send leads from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Channel {
    Telegram,
    /// Keyed by the sender's phone number in international digits (WhatsApp's `wa_id`).
    WhatsApp,
}

impl Channel {
    /// Column in `auth.users` holding the linked id. Fixed strings only.
    fn column(self) -> &'static str {
        match self {
            Channel::Telegram => "telegram_id",
            Channel::WhatsApp => "whatsapp_id",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("البريد الإلكتروني غير صحيح")]
    InvalidEmail,
    #[error("الرمز غير صحيح أو منتهي")]
    InvalidCode,
    #[error("محاولات كثيرة، اطلب رمزاً جديداً")]
    TooManyAttempts,
    #[error("طلبات كثيرة، حاول بعد قليل")]
    TooManyRequests,
    #[error("محاولات خاطئة كثيرة اليوم، حاول غداً أو ادخل بحساب Google")]
    LockedForToday,
    #[error("هذا الحساب غير مسموح له بالدخول")]
    NotAllowed,
    #[error("تعذر إرسال البريد، حاول مرة أخرى")]
    Mail(String),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

impl AuthError {
    /// User-safe Arabic error message that never leaks internal SQL/DB details.
    pub fn public_message(&self) -> String {
        match self {
            AuthError::Db(_) => "حدث خطأ، حاول مرة أخرى".to_string(),
            other => other.to_string(),
        }
    }
}

/// What happened when a chat account redeemed a link token.
#[derive(Debug)]
pub enum LinkOutcome {
    /// The chat now sends leads to this user.
    Linked(CurrentUser),
    /// The chat is linked to another account (this email) and was left there.
    LinkedElsewhere { email: String },
    /// The token is unknown, used or expired.
    Invalid,
}

/// Delivers login codes. Production uses [`MailerCodeSender`] (a background job).
#[async_trait::async_trait]
pub trait CodeMailer: Send + Sync {
    async fn send_login_code(&self, email: &str, code: &str) -> Result<(), String>;
}

/// Queues the login-code email on the mailer's background job.
#[derive(Debug)]
pub struct MailerCodeSender {
    pub mailer: mailer::Mailer,
    /// Public site address, used for the logo and link in the email.
    pub public_url: String,
}

#[async_trait::async_trait]
impl CodeMailer for MailerCodeSender {
    async fn send_login_code(&self, email: &str, code: &str) -> Result<(), String> {
        self.mailer
            .queue(&login_code_email(email, code, &self.public_url))
            .await
            .map_err(|e| e.to_string())
    }
}

#[derive(Template)]
#[template(path = "email_code.html")]
struct CodeEmailHtml<'a> {
    code: &'a str,
    minutes: i32,
    public_url: &'a str,
}

/// The branded sign-in email: Arabic RTL HTML plus a plain-text fallback.
pub fn login_code_email(to: &str, code: &str, public_url: &str) -> mailer::Email {
    let public_url = public_url.trim_end_matches('/');
    let text = format!(
        "رمز الدخول إلى AQRGO هو: {code}\n\nالرمز صالح لمدة {CODE_TTL_MINUTES} دقائق. إذا لم تطلبه فتجاهل هذه الرسالة.\n\nYour AQRGO sign-in code is {code}"
    );
    let html = CodeEmailHtml {
        code,
        minutes: CODE_TTL_MINUTES,
        public_url,
    }
    .render()
    .ok();
    mailer::Email {
        to: to.to_string(),
        subject: format!("رمز الدخول: {code}"),
        text,
        html,
    }
}

#[derive(Clone, Debug, Default)]
pub struct AuthConfig {
    /// Lowercase emails allowed to sign in. Empty means anyone may sign up.
    pub allowed_emails: Vec<String>,
    /// A fixed login for Apple's App Store reviewers, who can't read our emails.
    pub review_login: Option<ReviewLogin>,
}

/// One email that signs in with a fixed code and gets no email. The code must
/// be at least [`ReviewLogin::MIN_CODE`] digits so it can't be guessed.
#[derive(Clone, Debug)]
pub struct ReviewLogin {
    email: String,
    code: String,
}

impl ReviewLogin {
    pub const MIN_CODE: usize = 10;

    /// `None` (review login off) unless the email is valid and the code long enough.
    pub fn new(email: &str, code: &str) -> Option<Self> {
        let email = normalize_email(email).ok()?;
        let code: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
        (code.len() >= Self::MIN_CODE).then_some(Self { email, code })
    }
}

impl AuthConfig {
    fn allows(&self, email: &str) -> bool {
        self.allowed_emails.is_empty()
            || self
                .allowed_emails
                .iter()
                .any(|e| e.eq_ignore_ascii_case(email))
            || self
                .review_login
                .as_ref()
                .is_some_and(|r| r.email.eq_ignore_ascii_case(email))
    }
}

#[derive(Clone)]
pub struct AuthService {
    pool: PgPool,
    mailer: Arc<dyn CodeMailer>,
    config: AuthConfig,
}

/// Leaves out the config, which holds signing secrets.
impl std::fmt::Debug for AuthService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthService").finish_non_exhaustive()
    }
}

impl AuthService {
    pub(crate) fn pool(&self) -> &PgPool {
        &self.pool
    }
}

fn sha256_hex(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

fn random_token() -> String {
    rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(40)
        .map(char::from)
        .collect()
}

/// Characters for link codes: no 0/O, 1/I/L look-alikes.
const LINK_ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";

fn link_code() -> String {
    let mut rng = rand::thread_rng();
    (0..8)
        .map(|_| LINK_ALPHABET[rng.gen_range(0..LINK_ALPHABET.len())] as char)
        .collect()
}

/// A link code as typed: case and dashes or spaces don't matter.
fn normalize_link_code(typed: &str) -> String {
    typed
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect::<String>()
        .to_uppercase()
}

fn normalize_email(raw: &str) -> Result<String, AuthError> {
    let e = raw.trim().to_lowercase();
    let valid = e.len() <= 254
        && !e.contains(char::is_whitespace)
        && matches!(e.split_once('@'), Some((local, domain)) if !local.is_empty() && domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.') && !domain.contains('@'));
    if valid {
        Ok(e)
    } else {
        Err(AuthError::InvalidEmail)
    }
}

/// The longest display name kept (longer input is cut).
const MAX_NAME_CHARS: usize = 80;

/// What the auth module keeps about one account (see
/// [`AuthService::account_record`]). Holds no secrets: codes and session
/// tokens are stored only as hashes and are never exported.
#[derive(Clone, Debug, serde::Serialize)]
pub struct AccountRecord {
    pub id: i64,
    pub email: String,
    pub name: String,
    pub created_at: DateTime<Utc>,
    pub last_login_at: Option<DateTime<Utc>>,
    /// Other addresses that sign in to this account (Apple relay and the like).
    pub other_sign_in_emails: Vec<String>,
    pub telegram_id: Option<i64>,
    pub whatsapp_id: Option<i64>,
    pub active_sessions: i64,
}

#[derive(sqlx::FromRow)]
struct AccountRow {
    id: i64,
    email: String,
    name: String,
    created_at: DateTime<Utc>,
    last_login_at: Option<DateTime<Utc>>,
    telegram_id: Option<i64>,
    whatsapp_id: Option<i64>,
}

#[derive(sqlx::FromRow)]
struct UserRow {
    id: i64,
    email: String,
    name: String,
}

impl From<UserRow> for CurrentUser {
    fn from(r: UserRow) -> Self {
        let name = if r.name.is_empty() {
            r.email.split('@').next().unwrap_or_default().to_string()
        } else {
            r.name
        };
        CurrentUser::solo(r.id, r.email, name)
    }
}

impl AuthService {
    pub fn new(pool: PgPool, mailer: Arc<dyn CodeMailer>, config: AuthConfig) -> Self {
        Self {
            pool,
            mailer,
            config,
        }
    }

    fn review_login(&self, email: &str) -> Option<&ReviewLogin> {
        self.config
            .review_login
            .as_ref()
            .filter(|r| r.email == email)
    }

    /// Emails a fresh 6-digit code. For emails outside the allow-list this
    /// quietly does nothing, so the page doesn't reveal who has access.
    pub async fn request_code(&self, raw_email: &str) -> Result<(), AuthError> {
        let email = normalize_email(raw_email)?;
        if self.review_login(&email).is_some() {
            return Ok(());
        }
        if !self.config.allows(&email) {
            // No address in the log: it is personal data of someone with no account.
            tracing::info!("login code requested for email outside allow-list");
            return Ok(());
        }
        if self.failures_today(&email).await? >= MAX_FAILURES_PER_DAY {
            return Err(AuthError::LockedForToday);
        }
        let recent: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM auth.login_codes WHERE email = $1 AND created_at > now() - interval '1 hour'",
        )
        .bind(&email)
        .fetch_one(&self.pool)
        .await?;
        if recent >= MAX_CODES_PER_HOUR {
            return Err(AuthError::TooManyRequests);
        }
        let code = format!("{:06}", rand::thread_rng().gen_range(0..1_000_000));
        let mut tx = self.pool.begin().await?;
        // Only the newest code is valid.
        sqlx::query(
            "UPDATE auth.login_codes SET used_at = now() WHERE email = $1 AND used_at IS NULL",
        )
        .bind(&email)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO auth.login_codes (email, code_hash, expires_at)
             VALUES ($1, $2, now() + make_interval(mins => $3))",
        )
        .bind(&email)
        .bind(sha256_hex(&format!("{email}:{code}")))
        .bind(CODE_TTL_MINUTES)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.mailer
            .send_login_code(&email, &code)
            .await
            .map_err(AuthError::Mail)
    }

    /// Checks the code and returns a new session token.
    pub async fn verify_code(&self, raw_email: &str, raw_code: &str) -> Result<String, AuthError> {
        let email = normalize_email(raw_email)?;
        let code: String = common::digits::to_ascii_digits(raw_code)
            .chars()
            .filter(|c| c.is_ascii_digit())
            .collect();
        if let Some(review) = self.review_login(&email) {
            if !bool::from(code.as_bytes().ct_eq(review.code.as_bytes())) {
                return Err(AuthError::InvalidCode);
            }
            let user_id = self.upsert_user(&email, None).await?;
            return self.new_session(user_id).await;
        }
        let row: Option<(i64, String)> = sqlx::query_as(
            "SELECT id, code_hash FROM auth.login_codes
             WHERE email = $1 AND used_at IS NULL AND expires_at > now()
             ORDER BY created_at DESC LIMIT 1",
        )
        .bind(&email)
        .fetch_optional(&self.pool)
        .await?;
        let Some((id, hash)) = row else {
            return Err(AuthError::InvalidCode);
        };
        if self.failures_today(&email).await? >= MAX_FAILURES_PER_DAY {
            return Err(AuthError::LockedForToday);
        }
        // Reserve one attempt atomically before checking, so a burst of
        // parallel guesses can't all slip under the limit.
        let reserved = sqlx::query(
            "UPDATE auth.login_codes SET attempts = attempts + 1 WHERE id = $1 AND attempts < $2",
        )
        .bind(id)
        .bind(MAX_ATTEMPTS)
        .execute(&self.pool)
        .await?;
        if reserved.rows_affected() == 0 {
            return Err(AuthError::TooManyAttempts);
        }
        let given = sha256_hex(&format!("{email}:{code}"));
        if !bool::from(given.as_bytes().ct_eq(hash.as_bytes())) {
            sqlx::query("UPDATE auth.login_codes SET failures = failures + 1 WHERE id = $1")
                .bind(id)
                .execute(&self.pool)
                .await?;
            return Err(AuthError::InvalidCode);
        }
        let used = sqlx::query(
            "UPDATE auth.login_codes SET used_at = now() WHERE id = $1 AND used_at IS NULL",
        )
        .bind(id)
        .execute(&self.pool)
        .await?;
        if used.rows_affected() == 0 {
            return Err(AuthError::InvalidCode);
        }
        let user_id = self.upsert_user(&email, None).await?;
        self.new_session(user_id).await
    }

    /// Wrong codes typed for `email` in the last 24 hours, across its codes.
    async fn failures_today(&self, email: &str) -> Result<i64, AuthError> {
        Ok(sqlx::query_scalar(
            "SELECT coalesce(sum(failures), 0)::bigint FROM auth.login_codes
             WHERE email = $1 AND created_at > now() - interval '24 hours'",
        )
        .bind(email)
        .fetch_one(&self.pool)
        .await?)
    }

    /// Upserts a user for a verified email without minting a session yet
    /// (used when handing sign-in back to the phone/desktop app via PKCE).
    pub async fn upsert_verified_email(
        &self,
        raw_email: &str,
        name: &str,
    ) -> Result<i64, AuthError> {
        let email = normalize_email(raw_email)?;
        // Linked aliases (such as Apple's Hide My Email relay addresses) belong to
        // their primary account, so check the primary email against ALLOWED_EMAILS.
        let linked: Option<(i64, String)> = sqlx::query_as(
            "SELECT u.id, u.email
               FROM auth.sign_in_emails e
               JOIN auth.users u ON u.id = e.user_id
              WHERE e.email = $1",
        )
        .bind(&email)
        .fetch_optional(&self.pool)
        .await?;
        if let Some((id, primary_email)) = linked {
            if !self.config.allows(&primary_email) {
                return Err(AuthError::NotAllowed);
            }
            sqlx::query("UPDATE auth.users SET last_login_at = now() WHERE id = $1")
                .bind(id)
                .execute(&self.pool)
                .await?;
            return Ok(id);
        }
        if !self.config.allows(&email) {
            return Err(AuthError::NotAllowed);
        }
        self.upsert_user(&email, Some(name.trim()).filter(|n| !n.is_empty()))
            .await
    }

    /// Mints a new session for an existing user after checking they are still allowed.
    pub async fn issue_session(&self, user_id: i64) -> Result<String, AuthError> {
        let email: Option<String> =
            sqlx::query_scalar("SELECT email FROM auth.users WHERE id = $1")
                .bind(user_id)
                .fetch_optional(&self.pool)
                .await?;
        if !email.is_some_and(|e| self.config.allows(&e)) {
            return Err(AuthError::NotAllowed);
        }
        self.new_session(user_id).await
    }

    /// For identity providers that already verified the email (Google).
    pub async fn sign_in_verified_email(
        &self,
        raw_email: &str,
        name: &str,
    ) -> Result<String, AuthError> {
        let user_id = self.upsert_verified_email(raw_email, name).await?;
        self.new_session(user_id).await
    }

    /// Makes `raw_email` sign in to `user_id` too (see the `sign_in_emails`
    /// table). The caller must have proved the email is the user's, e.g. with
    /// a fresh Apple identity token. Re-linking moves the email; linking the
    /// account's own email does nothing.
    pub async fn add_sign_in_email(&self, user_id: i64, raw_email: &str) -> Result<(), AuthError> {
        let email = normalize_email(raw_email)?;
        sqlx::query(
            "INSERT INTO auth.sign_in_emails (email, user_id)
             SELECT $1, id FROM auth.users WHERE id = $2 AND email <> $1
             ON CONFLICT (email) DO UPDATE SET user_id = EXCLUDED.user_id, created_at = now()",
        )
        .bind(&email)
        .bind(user_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn upsert_user(&self, email: &str, name: Option<&str>) -> Result<i64, AuthError> {
        let linked: Option<i64> = sqlx::query_scalar(
            "UPDATE auth.users u SET last_login_at = now()
               FROM auth.sign_in_emails e
              WHERE e.email = $1 AND u.id = e.user_id
             RETURNING u.id",
        )
        .bind(email)
        .fetch_optional(&self.pool)
        .await?;
        if let Some(id) = linked {
            return Ok(id);
        }
        Ok(sqlx::query_scalar(
            "INSERT INTO auth.users (email, name, last_login_at) VALUES ($1, COALESCE($2, ''), now())
             ON CONFLICT (email) DO UPDATE SET last_login_at = now(),
                 name = CASE WHEN $2 IS NOT NULL THEN $2 ELSE auth.users.name END
             RETURNING id",
        )
        .bind(email)
        .bind(name)
        .fetch_one(&self.pool)
        .await?)
    }

    async fn new_session(&self, user_id: i64) -> Result<String, AuthError> {
        let token = random_token();
        sqlx::query(
            "INSERT INTO auth.sessions (token_hash, user_id, expires_at)
             VALUES ($1, $2, now() + make_interval(days => $3))",
        )
        .bind(sha256_hex(&token))
        .bind(user_id)
        .bind(SESSION_DAYS)
        .execute(&self.pool)
        .await?;
        Ok(token)
    }

    pub async fn user_for_session(&self, token: &str) -> Result<Option<CurrentUser>, AuthError> {
        let token_hash = sha256_hex(token);
        let row: Option<(i64, String, String, bool)> = sqlx::query_as(
            "SELECT u.id, u.email, u.name,
                    (s.expires_at < now() + make_interval(days => $2 - 1)) AS needs_refresh
               FROM auth.sessions s
               JOIN auth.users u ON u.id = s.user_id
              WHERE s.token_hash = $1 AND s.expires_at > now()",
        )
        .bind(&token_hash)
        .bind(SESSION_DAYS)
        .fetch_optional(&self.pool)
        .await?;
        // An email removed from ALLOWED_EMAILS loses its existing sessions too.
        let Some((id, email, name, needs_refresh)) =
            row.filter(|(_, email, _, _)| self.config.allows(email))
        else {
            return Ok(None);
        };
        // Sliding expiry: a session in use stays signed in until sign-out. It is
        // pushed forward at most once a day, so most requests don't write.
        if needs_refresh {
            sqlx::query(
                "UPDATE auth.sessions SET expires_at = now() + make_interval(days => $2)
                 WHERE token_hash = $1 AND expires_at < now() + make_interval(days => $2 - 1)",
            )
            .bind(&token_hash)
            .bind(SESSION_DAYS)
            .execute(&self.pool)
            .await?;
        }
        Ok(Some(UserRow { id, email, name }.into()))
    }

    /// Deletes the account, its sessions and chat links. Other modules delete
    /// their own data first (see the app's delete-account route).
    pub async fn delete_user(&self, user_id: i64) -> Result<(), AuthError> {
        let mut tx = self.pool.begin().await?;
        Self::delete_user_tx(&mut tx, user_id).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Deletes the account inside an existing transaction so all modules commit atomically.
    /// Returns when the account was made (None if it was already gone): with
    /// the id it names this one account even if a restored database later
    /// hands the same id to someone else.
    pub async fn delete_user_tx(
        conn: &mut sqlx::PgConnection,
        user_id: i64,
    ) -> Result<Option<DateTime<Utc>>, AuthError> {
        let row: Option<(String, DateTime<Utc>)> =
            sqlx::query_as("DELETE FROM auth.users WHERE id = $1 RETURNING email, created_at")
                .bind(user_id)
                .fetch_optional(&mut *conn)
                .await?;
        let Some((email, created_at)) = row else {
            return Ok(None);
        };
        sqlx::query("DELETE FROM auth.login_codes WHERE email = $1")
            .bind(email)
            .execute(&mut *conn)
            .await?;
        Ok(Some(created_at))
    }

    /// When the account was made, or None if there is no such account.
    pub async fn created_at(&self, user_id: i64) -> Result<Option<DateTime<Utc>>, AuthError> {
        Ok(
            sqlx::query_scalar("SELECT created_at FROM auth.users WHERE id = $1")
                .bind(user_id)
                .fetch_optional(&self.pool)
                .await?,
        )
    }

    pub async fn sign_out(&self, token: &str) -> Result<(), AuthError> {
        sqlx::query("DELETE FROM auth.sessions WHERE token_hash = $1")
            .bind(sha256_hex(token))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// One-time code that links a chat account to this user: the Telegram
    /// deep link `t.me/<bot>?start=<code>`, or the WhatsApp message
    /// `ربط حسابي في AQRGO: <code>`. Short (`XXXX-XXXX`) so it reads well in
    /// a chat; it expires in minutes and is single use.
    pub async fn create_link(&self, user_id: i64) -> Result<String, AuthError> {
        let code = link_code();
        let token = format!("{}-{}", &code[..4], &code[4..]);
        sqlx::query(
            "INSERT INTO auth.telegram_link_tokens (token_hash, user_id, expires_at)
             VALUES ($1, $2, now() + make_interval(mins => $3))",
        )
        .bind(sha256_hex(&code))
        .bind(user_id)
        .bind(LINK_MINUTES)
        .execute(&self.pool)
        .await?;
        Ok(token)
    }

    /// Links the chat account `id` on `channel` to the token's user, replacing
    /// that user's earlier link on the channel. A chat already linked to a
    /// *different* user is never moved: it must be unlinked from that account
    /// first, so someone else's link can't quietly redirect your leads. The
    /// token is kept in that case, so it works once the chat is unlinked.
    pub async fn redeem_link(
        &self,
        channel: Channel,
        token: &str,
        id: i64,
    ) -> Result<LinkOutcome, AuthError> {
        let col = channel.column();
        let mut tx = self.pool.begin().await?;
        let user_id: Option<i64> = sqlx::query_scalar(
            "DELETE FROM auth.telegram_link_tokens WHERE token_hash = $1 AND expires_at > now() RETURNING user_id",
        )
        .bind(sha256_hex(&normalize_link_code(token)))
        .fetch_optional(&mut *tx)
        .await?;
        let Some(user_id) = user_id else {
            return Ok(LinkOutcome::Invalid);
        };
        let current: Option<(i64, String)> = sqlx::query_as(&format!(
            "SELECT id, email FROM auth.users WHERE {col} = $1 FOR UPDATE"
        ))
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some((owner, email)) = current {
            if owner != user_id {
                tx.rollback().await?;
                return Ok(LinkOutcome::LinkedElsewhere { email });
            }
        }
        let row: UserRow = sqlx::query_as(&format!(
            "UPDATE auth.users SET {col} = $2 WHERE id = $1 RETURNING id, email, name"
        ))
        .bind(user_id)
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(LinkOutcome::Linked(row.into()))
    }

    /// The user whose `channel` account is `id`, if linked.
    pub async fn user_for(
        &self,
        channel: Channel,
        id: i64,
    ) -> Result<Option<CurrentUser>, AuthError> {
        let row: Option<UserRow> = sqlx::query_as(&format!(
            "SELECT id, email, name FROM auth.users WHERE {} = $1",
            channel.column()
        ))
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.filter(|u| self.config.allows(&u.email)).map(Into::into))
    }

    pub async fn linked(&self, channel: Channel, user_id: i64) -> Result<bool, AuthError> {
        Ok(sqlx::query_scalar(&format!(
            "SELECT {} IS NOT NULL FROM auth.users WHERE id = $1",
            channel.column()
        ))
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await?
        .unwrap_or(false))
    }

    /// The addresses besides the primary one that sign in to `user_id`
    /// (such as an Apple "Hide My Email" relay address), lowercase.
    pub async fn other_sign_in_emails(&self, user_id: i64) -> Result<Vec<String>, AuthError> {
        Ok(sqlx::query_scalar(
            "SELECT email FROM auth.sign_in_emails WHERE user_id = $1 ORDER BY created_at",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?)
    }

    /// Everything the auth module keeps about one account, for the person's
    /// own data export (PDPL right of access). `None` once it is deleted.
    pub async fn account_record(&self, user_id: i64) -> Result<Option<AccountRecord>, AuthError> {
        let row: Option<AccountRow> = sqlx::query_as(
            "SELECT id, email, name, created_at, last_login_at, telegram_id, whatsapp_id
             FROM auth.users WHERE id = $1",
        )
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let other_sign_in_emails: Vec<String> = sqlx::query_scalar(
            "SELECT email FROM auth.sign_in_emails WHERE user_id = $1 ORDER BY created_at",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;
        let active_sessions: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM auth.sessions WHERE user_id = $1 AND expires_at > now()",
        )
        .bind(user_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(Some(AccountRecord {
            id: row.id,
            email: row.email,
            name: row.name,
            created_at: row.created_at,
            last_login_at: row.last_login_at,
            other_sign_in_emails,
            telegram_id: row.telegram_id,
            whatsapp_id: row.whatsapp_id,
            active_sessions,
        }))
    }

    /// Corrects the account's display name (PDPL right of correction).
    pub async fn rename(&self, user_id: i64, raw_name: &str) -> Result<(), AuthError> {
        let name: String = raw_name.trim().chars().take(MAX_NAME_CHARS).collect();
        sqlx::query("UPDATE auth.users SET name = $2 WHERE id = $1")
            .bind(user_id)
            .bind(name)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Retention sweep: drops sign-in records nobody needs any more, so
    /// emails of people who never finished signing in are not kept.
    /// Login codes live two days (the lockout looks back one); expired
    /// sessions, link tokens and app hand-offs go at once.
    pub async fn cleanup(&self) -> Result<(), AuthError> {
        for sql in [
            "DELETE FROM auth.login_codes WHERE created_at < now() - interval '2 days'",
            "DELETE FROM auth.sessions WHERE expires_at < now()",
            "DELETE FROM auth.telegram_link_tokens WHERE expires_at < now()",
            "DELETE FROM auth.app_handoffs WHERE expires_at < now()",
        ] {
            sqlx::query(sql).execute(&self.pool).await?;
        }
        Ok(())
    }

    pub async fn unlink(&self, channel: Channel, user_id: i64) -> Result<(), AuthError> {
        sqlx::query(&format!(
            "UPDATE auth.users SET {} = NULL WHERE id = $1",
            channel.column()
        ))
        .bind(user_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn email_normalization() {
        assert_eq!(normalize_email("  A@B.com ").unwrap(), "a@b.com");
        for bad in ["", "a", "a@b", "@b.com", "a@.com", "a b@c.com", "a@b.com."] {
            assert!(normalize_email(bad).is_err(), "{bad}");
        }
    }
}
