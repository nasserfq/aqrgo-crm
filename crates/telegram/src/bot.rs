use std::{
    collections::HashMap,
    sync::{Arc, Mutex, Weak},
};

use ai::LeadExtractor;
use auth::{AuthService, Channel, LinkOutcome};
use common::{dates, html_escape, CurrentUser};
use listings::{
    ListingInput, ListingsService, Source, BUILDING_FIELDS, FIELDS, OFFER_TYPE_SUGGESTIONS,
};
use sqlx::PgPool;

use crate::store::{Mode, Store};

/// What arrives from Telegram, already stripped of everything we don't use.
#[derive(Clone, Debug)]
pub enum Incoming {
    Text {
        chat_id: i64,
        from_id: i64,
        text: String,
    },
    Callback {
        chat_id: i64,
        from_id: i64,
        message_id: i32,
        callback_id: String,
        data: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Buttons {
    None,
    /// Buttons under the message: (label, callback data).
    Inline(Vec<Vec<(String, String)>>),
    /// Quick-reply keyboard that types its label.
    Reply(Vec<Vec<String>>),
    RemoveReply,
}

/// Where the bot's replies go. Messages use Telegram's HTML subset (`<b>`
/// and escaped text); other channels convert it.
#[async_trait::async_trait]
pub trait Outbox: Send + Sync {
    /// Which chat app this outbox talks to; chat and sender ids are per channel.
    fn channel(&self) -> Channel {
        Channel::Telegram
    }
    async fn send(&self, chat_id: i64, text: &str, buttons: Buttons) -> Result<i32, String>;
    async fn edit(
        &self,
        chat_id: i64,
        message_id: i32,
        text: &str,
        buttons: Buttons,
    ) -> Result<(), String>;
    async fn answer_callback(&self, callback_id: &str, text: Option<&str>) -> Result<(), String>;
}

#[derive(Debug, thiserror::Error)]
pub enum BotError {
    #[error(transparent)]
    Db(#[from] sqlx::Error),
    #[error("auth: {0}")]
    Auth(#[from] auth::AuthError),
    #[error("listings: {0}")]
    Listings(#[from] listings::ListingsError),
    #[error("telegram: {0}")]
    Send(String),
}

const SKIP: &str = "⏭ تخطي";
const CANCEL: &str = "❌ إلغاء";
const TODAY: &str = "اليوم";
const MENU_NEW: &str = "➕ عرض خطوة بخطوة";
const MENU_LAST: &str = "📋 آخر العروض";
const DATE_FIELD: &str = "listed_on";

type ChatLocks = Arc<Mutex<HashMap<(Channel, i64), Weak<tokio::sync::Mutex<()>>>>>;

#[derive(Clone)]
pub struct Bot {
    store: Store,
    auth: AuthService,
    listings: ListingsService,
    /// Puts each person in their office; without it everyone works alone.
    teams: Option<teams::TeamsService>,
    extractor: Option<Arc<dyn LeadExtractor>>,
    /// Caps paid AI reads per person and office (shared with the app's paste box).
    ai_budget: common::rate_limit::AiBudget,
    chat_locks: ChatLocks,
}

impl std::fmt::Debug for Bot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Bot")
            .field("extractor", &self.extractor.is_some())
            .finish_non_exhaustive()
    }
}

fn label(key: &str) -> &'static str {
    if key == DATE_FIELD {
        return "اليوم والتاريخ";
    }
    FIELDS
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, l)| *l)
        .unwrap_or("")
}

/// The code in a link message: Telegram's `/start <code>` deep link, the
/// `ربط حسابي في AQRGO: <code>` text that the WhatsApp link pre-fills, or the
/// shorter `ربط <code>`. Requires a single-line ASCII code so ordinary Arabic
/// messages starting with «ربط » are never hijacked.
fn link_token(text: &str) -> Option<&str> {
    if text.contains(['\n', '\r']) {
        return None;
    }
    let candidate = text
        .strip_prefix("/start ")
        .or_else(|| text.strip_prefix("ربط حسابي في AQRGO:"))
        .or_else(|| text.strip_prefix("ربط "))?
        .trim();
    let ok = (6..=16).contains(&candidate.len())
        && candidate
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-');
    ok.then_some(candidate)
}

#[cfg(test)]
mod link_token_tests {
    use super::link_token;

    #[test]
    fn matches_only_single_line_ascii_link_codes() {
        assert_eq!(link_token("/start ABCD-EF23"), Some("ABCD-EF23"));
        assert_eq!(
            link_token("ربط حسابي في AQRGO: ABCD-EF23"),
            Some("ABCD-EF23")
        );
        assert_eq!(link_token("ربط ABCD-EF23"), Some("ABCD-EF23"));
        assert_eq!(link_token("ربط مباشر مع المالك"), None);
        assert_eq!(link_token("ربط مباشر مع المالك\nفيلا للبيع"), None);
        assert_eq!(link_token("ربط كهرباء وماء جاهز"), None);
    }
}

fn link_label(channel: Channel) -> &'static str {
    match channel {
        Channel::Telegram => "ربط تيليجرام",
        Channel::WhatsApp => "ربط واتساب",
    }
}

fn source(channel: Channel) -> Source {
    match channel {
        Channel::Telegram => Source::Telegram,
        Channel::WhatsApp => Source::WhatsApp,
    }
}

/// Several lines, or a long paragraph: a whole lead rather than one answer.
fn looks_like_full_lead(text: &str) -> bool {
    text.lines().filter(|l| !l.trim().is_empty()).count() >= 3 || text.chars().count() > 150
}

fn menu() -> Buttons {
    Buttons::Reply(vec![vec![MENU_NEW.into()], vec![MENU_LAST.into()]])
}

fn preview_text(d: &ListingInput) -> String {
    let mut s = String::from("📝 <b>مسودة عرض</b>\n");
    for (key, lbl) in FIELDS {
        let v = d.get(key);
        if !v.is_empty() {
            s.push_str(&format!("<b>{lbl}:</b> {}\n", html_escape(v)));
        }
    }
    let date = d.listed_on.unwrap_or_else(dates::today_riyadh);
    s.push_str(&format!(
        "<b>اليوم والتاريخ:</b> {}\n",
        dates::full_ar_display(date)
    ));
    s
}

fn preview_buttons(id: i64) -> Buttons {
    Buttons::Inline(vec![vec![
        ("✅ حفظ".into(), format!("s:{id}")),
        ("✏️ تعديل".into(), format!("e:{id}")),
        ("❌ إلغاء".into(), format!("x:{id}")),
    ]])
}

fn field_buttons(id: i64) -> Buttons {
    let mut keys: Vec<&str> = FIELDS.iter().map(|(k, _)| *k).collect();
    keys.push(DATE_FIELD);
    let mut rows: Vec<Vec<(String, String)>> = keys
        .chunks(2)
        .map(|c| {
            c.iter()
                .map(|k| (label(k).to_string(), format!("f:{id}:{k}")))
                .collect()
        })
        .collect();
    rows.push(vec![("↩️ رجوع".into(), format!("b:{id}"))]);
    Buttons::Inline(rows)
}

fn field_prompt_buttons(key: &str) -> Buttons {
    let mut rows: Vec<Vec<String>> = Vec::new();
    if key == "offer_type" {
        rows.extend(
            OFFER_TYPE_SUGGESTIONS
                .chunks(2)
                .map(|c| c.iter().map(|s| s.to_string()).collect()),
        );
    }
    if key == DATE_FIELD {
        rows.push(vec![TODAY.into(), "أمس".into()]);
    }
    rows.push(vec![SKIP.into(), CANCEL.into()]);
    Buttons::Reply(rows)
}

/// The order the step-by-step flow asks in.
fn next_field(current: &str) -> Option<&'static str> {
    let steps: Vec<&'static str> = FIELDS
        .iter()
        .map(|(k, _)| *k)
        .filter(|k| !BUILDING_FIELDS.contains(k))
        .chain([DATE_FIELD])
        .collect();
    let i = steps.iter().position(|k| *k == current)?;
    steps.get(i + 1).copied()
}

fn summary_line(l: &listings::Listing) -> String {
    let mut parts = vec![l.offer_type.as_str(), l.location.as_str(), l.price.as_str()];
    parts.retain(|p| !p.is_empty());
    format!(
        "<b>{}</b> · {} · {}",
        l.number(),
        html_escape(&parts.join(" · ")),
        l.status().label_ar()
    )
}

impl Bot {
    pub fn new(
        pool: PgPool,
        auth: AuthService,
        listings: ListingsService,
        extractor: Option<Arc<dyn LeadExtractor>>,
    ) -> Self {
        Self {
            store: Store::new(pool),
            auth,
            listings,
            teams: None,
            extractor,
            ai_budget: common::rate_limit::AiBudget::default(),
            chat_locks: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Leads go into the office each person works in (see the `teams` module).
    pub fn with_teams(mut self, teams: teams::TeamsService) -> Self {
        self.teams = Some(teams);
        self
    }

    /// Shares one AI budget with the other channels; without it the bot keeps
    /// its own, with the default limits.
    pub fn with_ai_budget(mut self, budget: common::rate_limit::AiBudget) -> Self {
        self.ai_budget = budget;
        self
    }

    /// The person behind a linked chat, placed in their office.
    async fn linked_user(
        &self,
        channel: Channel,
        from: i64,
    ) -> Result<Option<common::CurrentUser>, BotError> {
        let Some(user) = self.auth.user_for(channel, from).await? else {
            return Ok(None);
        };
        Ok(Some(match &self.teams {
            Some(t) => t.place(user).await?,
            None => user,
        }))
    }

    pub async fn cleanup(&self) -> Result<(), sqlx::Error> {
        self.store.cleanup().await
    }

    /// Serializes concurrent worker updates for the same `(channel, chat_id)` so rapid
    /// messages or double-taps cannot race on `chat_state` / `drafts`.
    fn chat_lock(&self, channel: Channel, chat_id: i64) -> Arc<tokio::sync::Mutex<()>> {
        let mut map = self.chat_locks.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() > 1024 {
            map.retain(|_, v| v.strong_count() > 0);
        }
        if let Some(existing) = map.get(&(channel, chat_id)).and_then(Weak::upgrade) {
            return existing;
        }
        let lock = Arc::new(tokio::sync::Mutex::new(()));
        map.insert((channel, chat_id), Arc::downgrade(&lock));
        lock
    }

    pub async fn handle(&self, out: &dyn Outbox, msg: Incoming) -> Result<(), BotError> {
        let chat_id = match &msg {
            Incoming::Text { chat_id, .. } | Incoming::Callback { chat_id, .. } => *chat_id,
        };
        let lock = self.chat_lock(out.channel(), chat_id);
        let _guard = lock.lock().await;
        match msg {
            Incoming::Text {
                chat_id,
                from_id,
                text,
            } => self.on_text(out, chat_id, from_id, text.trim()).await,
            Incoming::Callback {
                chat_id,
                from_id,
                message_id,
                callback_id,
                data,
            } => {
                let r = self
                    .on_callback(out, chat_id, from_id, message_id, &data)
                    .await;
                let _ = out.answer_callback(&callback_id, None).await;
                r
            }
        }
    }

    async fn send(
        &self,
        out: &dyn Outbox,
        chat: i64,
        text: &str,
        b: Buttons,
    ) -> Result<i32, BotError> {
        out.send(chat, text, b).await.map_err(BotError::Send)
    }

    async fn on_text(
        &self,
        out: &dyn Outbox,
        chat: i64,
        from: i64,
        text: &str,
    ) -> Result<(), BotError> {
        let channel = out.channel();
        if let Some(token) = link_token(text) {
            return match self.auth.redeem_link(channel, token, from).await? {
                LinkOutcome::Linked(user) => {
                    let msg = format!(
                        "تم ربط حسابك ✅ ({})\n\nأرسل أي عرض أو طلب كما تكتبه (أو أعد توجيه الرسالة) وسأرتبه في جدولك، ثم أعرضه عليك قبل الحفظ.",
                        html_escape(&user.email)
                    );
                    self.send(out, chat, &msg, menu()).await.map(|_| ())
                }
                LinkOutcome::LinkedElsewhere { email } => {
                    let msg = format!(
                        "هذه المحادثة مربوطة بحساب آخر ({}). لم نغيّر شيئاً.\n\nإن كان هذا حسابك وتريد نقلها، افصلها أولاً من ذلك الحساب: حسابي ← {}، ثم افتح الرابط مرة أخرى.",
                        html_escape(&email),
                        link_label(channel)
                    );
                    self.send(out, chat, &msg, Buttons::None).await.map(|_| ())
                }
                LinkOutcome::Invalid => {
                    let msg = format!(
                        "رابط الربط غير صالح أو منتهي. أنشئ رابطاً جديداً من الموقع: حسابي ← {}.",
                        link_label(channel)
                    );
                    self.send(out, chat, &msg, Buttons::None).await.map(|_| ())
                }
            };
        }

        let Some(user) = self.linked_user(channel, from).await? else {
            let msg = format!(
                "مرحباً 👋 هذا بوت AQRGO، يرتّب عروضك العقارية في جدولك.\nلاستخدامه اربط حسابك أولاً: افتح الموقع ← حسابي ← {}.",
                link_label(channel)
            );
            return self.send(out, chat, &msg, Buttons::None).await.map(|_| ());
        };

        match text {
            "/start" | "/help" => {
                return self
                    .send(out, chat, "أرسل العرض كنص حر وسأرتبه في الجدول.\n/new إضافة خطوة بخطوة\n/last آخر العروض\n/cancel إلغاء", menu())
                    .await
                    .map(|_| ());
            }
            "/cancel" | CANCEL | "إلغاء" => {
                let state = self.store.state(out.channel(), chat).await?;
                self.store.clear_state(out.channel(), chat).await?;
                // Cancelling a single field edit keeps the draft and its preview;
                // cancelling the step-by-step flow drops the half-filled draft.
                if let Some(st) = state {
                    if st.mode == Mode::Edit {
                        return self
                            .send(
                                out,
                                chat,
                                "تم إلغاء التعديل. المسودة كما هي.",
                                Buttons::RemoveReply,
                            )
                            .await
                            .map(|_| ());
                    }
                    self.store.take_draft(user.id, st.draft_id).await?;
                }
                return self.send(out, chat, "تم الإلغاء.", menu()).await.map(|_| ());
            }
            "/last" | MENU_LAST => return self.last(out, chat, &user).await,
            "/new" | MENU_NEW => {
                let draft = ListingInput::default();
                let id = self.store.create_draft(user.id, &draft).await?;
                self.store
                    .set_state(out.channel(), chat, id, Mode::Guided, "offer_type")
                    .await?;
                return self.ask(out, chat, "offer_type").await;
            }
            _ => {}
        }

        if let Some(st) = self.store.state(out.channel(), chat).await? {
            // A whole lead pasted mid-form is meant for the AI, not for one field.
            if st.mode == Mode::Guided
                && self.extractor.is_some()
                && st.field != "details"
                && looks_like_full_lead(text)
            {
                self.store.clear_state(out.channel(), chat).await?;
                self.store.take_draft(user.id, st.draft_id).await?;
                return self.on_free_text(out, chat, &user, text).await;
            }
            return self.on_field_value(out, chat, &user, st, text).await;
        }
        self.on_free_text(out, chat, &user, text).await
    }

    async fn ask(&self, out: &dyn Outbox, chat: i64, key: &str) -> Result<(), BotError> {
        let q = if key == DATE_FIELD {
            "اليوم والتاريخ؟ اختر «اليوم» أو اكتب التاريخ مثل 13/11/2026".to_string()
        } else {
            format!("{}؟", label(key))
        };
        self.send(out, chat, &q, field_prompt_buttons(key))
            .await
            .map(|_| ())
    }

    async fn on_field_value(
        &self,
        out: &dyn Outbox,
        chat: i64,
        user: &CurrentUser,
        st: crate::store::ChatState,
        text: &str,
    ) -> Result<(), BotError> {
        let Some(mut draft) = self.store.draft(user.id, st.draft_id).await? else {
            self.store.clear_state(out.channel(), chat).await?;
            return self.on_free_text(out, chat, user, text).await;
        };
        if text != SKIP {
            if st.field == DATE_FIELD {
                match dates::parse_user_date(text, dates::today_riyadh()) {
                    Some(d) => draft.listed_on = Some(d),
                    None => {
                        return self
                            .send(
                                out,
                                chat,
                                "لم أفهم التاريخ. اكتبه مثل 13/11/2026 أو اختر «اليوم».",
                                field_prompt_buttons(DATE_FIELD),
                            )
                            .await
                            .map(|_| ());
                    }
                }
            } else {
                draft.set(&st.field, common::digits::to_ascii_digits(text));
            }
            self.store
                .update_draft(user.id, st.draft_id, &draft)
                .await?;
        }
        if st.mode == Mode::Guided {
            if let Some(next) = next_field(&st.field) {
                self.store
                    .set_state(out.channel(), chat, st.draft_id, Mode::Guided, next)
                    .await?;
                return self.ask(out, chat, next).await;
            }
        }
        self.store.clear_state(out.channel(), chat).await?;
        self.send(out, chat, "تمام 👌", Buttons::RemoveReply)
            .await?;
        self.send(
            out,
            chat,
            &preview_text(&draft),
            preview_buttons(st.draft_id),
        )
        .await
        .map(|_| ())
    }

    async fn on_free_text(
        &self,
        out: &dyn Outbox,
        chat: i64,
        user: &CurrentUser,
        text: &str,
    ) -> Result<(), BotError> {
        let Some(extractor) = &self.extractor else {
            return self
                .send(out, chat, "لإضافة عرض اضغط /new وسأسألك عن كل خانة.", menu())
                .await
                .map(|_| ());
        };
        if !self.ai_budget.allow(user.id, user.office) {
            tracing::warn!(
                user = user.id,
                office = user.office,
                "bot AI read over budget"
            );
            return self
                .send(out, chat, "أرسلت رسائل كثيرة خلال وقت قصير، فأوقفت القراءة الآلية مؤقتاً. حاول بعد قليل، أو اضغط /new لإضافة العرض خطوة بخطوة.", menu())
                .await
                .map(|_| ());
        }
        self.send(out, chat, "⏳ أقرأ الرسالة وأرتبها…", Buttons::None)
            .await?;
        let today = dates::today_riyadh();
        match extractor.extract(text, today).await {
            Ok(drafts) if drafts.is_empty() => {
                self.send(out, chat, "لم أجد عرضاً عقارياً في الرسالة. أرسل تفاصيل العرض، أو اضغط /new للإضافة خطوة بخطوة.", menu())
                    .await
                    .map(|_| ())
            }
            Ok(drafts) => {
                for d in drafts {
                    let id = self.store.create_draft(user.id, &d).await?;
                    self.send(out, chat, &preview_text(&d), preview_buttons(id)).await?;
                }
                Ok(())
            }
            Err(e) => {
                tracing::warn!(error = %e, "lead extraction failed");
                self.send(out, chat, "تعذرت قراءة الرسالة تلقائياً الآن. اضغط /new لإضافة العرض خطوة بخطوة.", menu())
                    .await
                    .map(|_| ())
            }
        }
    }

    async fn last(&self, out: &dyn Outbox, chat: i64, user: &CurrentUser) -> Result<(), BotError> {
        let rows = self.listings.recent(user.office, 5).await?;
        let text = if rows.is_empty() {
            "لا توجد عروض بعد.".to_string()
        } else {
            let mut s = String::from("📋 <b>آخر العروض</b>\n");
            for l in &rows {
                s.push_str(&summary_line(l));
                s.push('\n');
            }
            s
        };
        self.send(out, chat, &text, Buttons::None).await.map(|_| ())
    }

    async fn on_callback(
        &self,
        out: &dyn Outbox,
        chat: i64,
        from: i64,
        message_id: i32,
        data: &str,
    ) -> Result<(), BotError> {
        let Some(user) = self.linked_user(out.channel(), from).await? else {
            return Ok(());
        };
        let mut parts = data.splitn(3, ':');
        let (Some(action), Some(id)) = (
            parts.next(),
            parts.next().and_then(|s| s.parse::<i64>().ok()),
        ) else {
            return Ok(());
        };
        let field = parts.next();
        let edit = |text: String, b: Buttons| async move {
            out.edit(chat, message_id, &text, b)
                .await
                .map_err(BotError::Send)
        };

        match action {
            "s" => {
                // Take the draft and insert the listing in one transaction so a DB or
                // validation failure rolls back cleanly and keeps the original draft id.
                let mut tx = self.store.pool().begin().await?;
                let Some(draft) = Store::take_draft_tx(&mut tx, user.id, id).await? else {
                    return Ok(());
                };
                match ListingsService::create_tx(
                    &mut tx,
                    &user,
                    draft.clone(),
                    source(out.channel()),
                )
                .await
                {
                    Ok(l) => {
                        tx.commit().await?;
                        self.listings
                            .notify_created(&l, source(out.channel()))
                            .await;
                        edit(
                            format!(
                                "✅ تم الحفظ — رقم {}\nفي حساب: {}{}\n\n{}",
                                l.number(),
                                html_escape(&user.email),
                                if user.office_name.is_empty() {
                                    String::new()
                                } else {
                                    format!("\nفي: {}", html_escape(&user.office_name))
                                },
                                preview_text(&draft).replacen("📝 <b>مسودة عرض</b>\n", "", 1)
                            ),
                            Buttons::None,
                        )
                        .await
                    }
                    Err(listings::ListingsError::Invalid(msg)) => {
                        drop(tx);
                        edit(
                            format!("⚠️ {msg}\n\n{}", preview_text(&draft)),
                            preview_buttons(id),
                        )
                        .await
                    }
                    Err(e) => {
                        drop(tx);
                        let _ = edit(
                            format!("⚠️ تعذر الحفظ، حاول مرة أخرى.\n\n{}", preview_text(&draft)),
                            preview_buttons(id),
                        )
                        .await;
                        Err(e.into())
                    }
                }
            }
            "x" => {
                if self.store.take_draft(user.id, id).await?.is_some() {
                    edit("❌ أُلغي هذا العرض ولم يُحفظ.".into(), Buttons::None).await?;
                }
                Ok(())
            }
            "e" => match self.store.draft(user.id, id).await? {
                Some(d) => {
                    edit(
                        format!("{}\nاختر الخانة التي تريد تعديلها:", preview_text(&d)),
                        field_buttons(id),
                    )
                    .await
                }
                None => Ok(()),
            },
            "b" => match self.store.draft(user.id, id).await? {
                Some(d) => edit(preview_text(&d), preview_buttons(id)).await,
                None => Ok(()),
            },
            "f" => {
                let Some(key) =
                    field.filter(|k| *k == DATE_FIELD || FIELDS.iter().any(|(f, _)| f == k))
                else {
                    return Ok(());
                };
                let Some(d) = self.store.draft(user.id, id).await? else {
                    return Ok(());
                };
                self.store
                    .set_state(out.channel(), chat, id, Mode::Edit, key)
                    .await?;
                let current = if key == DATE_FIELD {
                    d.listed_on.map(dates::full_ar_display).unwrap_or_default()
                } else {
                    d.get(key).to_string()
                };
                let msg = if current.is_empty() {
                    format!("اكتب {}:", label(key))
                } else {
                    format!(
                        "اكتب {} الجديد.\nالحالي: {}",
                        label(key),
                        html_escape(&current)
                    )
                };
                self.send(out, chat, &msg, field_prompt_buttons(key))
                    .await
                    .map(|_| ())
            }
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guided_order_ends_with_the_date() {
        assert_eq!(next_field("offer_type"), Some("plan_no"));
        assert_eq!(
            next_field("broker"),
            Some("details"),
            "building details aren't asked one by one"
        );
        assert_eq!(next_field("details"), Some(DATE_FIELD));
        assert_eq!(next_field(DATE_FIELD), None);
    }
}
