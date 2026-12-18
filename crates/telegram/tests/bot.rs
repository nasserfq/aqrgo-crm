#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test: a failed step should fail the test"
)]

use std::sync::{Arc, Mutex};

use auth::{AuthConfig, AuthService, Channel, CodeMailer};
use chrono::NaiveDate;
use listings::{Filter, ListingInput, ListingsService};
use telegram::{Bot, Buttons, Incoming, Outbox};

// ---------- fakes ----------

#[allow(dead_code, reason = "fields are kept to read in failure output")]
#[derive(Clone, Debug)]
enum Out {
    Send {
        text: String,
        buttons: Buttons,
    },
    Edit {
        message_id: i32,
        text: String,
        buttons: Buttons,
    },
    Answer,
}

#[derive(Clone)]
struct Recorder(Arc<Mutex<Vec<Out>>>, Channel);

#[async_trait::async_trait]
impl Outbox for Recorder {
    fn channel(&self) -> Channel {
        self.1
    }
    async fn send(&self, _chat: i64, text: &str, buttons: Buttons) -> Result<i32, String> {
        let mut v = self.0.lock().unwrap();
        v.push(Out::Send {
            text: text.into(),
            buttons,
        });
        Ok(100 + i32::try_from(v.len()).unwrap())
    }
    async fn edit(
        &self,
        _chat: i64,
        message_id: i32,
        text: &str,
        buttons: Buttons,
    ) -> Result<(), String> {
        self.0.lock().unwrap().push(Out::Edit {
            message_id,
            text: text.into(),
            buttons,
        });
        Ok(())
    }
    async fn answer_callback(&self, _id: &str, _text: Option<&str>) -> Result<(), String> {
        self.0.lock().unwrap().push(Out::Answer);
        Ok(())
    }
}

impl Default for Recorder {
    fn default() -> Self {
        Recorder(Arc::default(), Channel::Telegram)
    }
}

impl Recorder {
    fn on(channel: Channel) -> Self {
        Recorder(Arc::default(), channel)
    }
    fn take(&self) -> Vec<Out> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
    fn last_text(&self) -> String {
        match self
            .0
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|o| !matches!(o, Out::Answer))
            .cloned()
        {
            Some(Out::Send { text, .. }) | Some(Out::Edit { text, .. }) => text,
            _ => panic!("nothing sent"),
        }
    }
    /// callback data of the inline button whose label contains `label`, on the latest message that has it
    fn button(&self, label: &str) -> String {
        for o in self.0.lock().unwrap().iter().rev() {
            if let Out::Send {
                buttons: Buttons::Inline(rows),
                ..
            }
            | Out::Edit {
                buttons: Buttons::Inline(rows),
                ..
            } = o
            {
                for (l, data) in rows.iter().flatten() {
                    if l.contains(label) {
                        return data.clone();
                    }
                }
            }
        }
        panic!("no button {label}");
    }
}

struct NoMail;
#[async_trait::async_trait]
impl CodeMailer for NoMail {
    async fn send_login_code(&self, _: &str, _: &str) -> Result<(), String> {
        Ok(())
    }
}

struct FakeAi(Result<Vec<ListingInput>, String>);
#[async_trait::async_trait]
impl ai::LeadExtractor for FakeAi {
    async fn extract(&self, _text: &str, _today: NaiveDate) -> Result<Vec<ListingInput>, String> {
        self.0.clone()
    }
}

// ---------- harness ----------

const CHAT: i64 = 555;
const TG_USER: i64 = 777;

struct World {
    bot: Bot,
    pool: sqlx::PgPool,
    out: Recorder,
    auth: AuthService,
    listings: ListingsService,
    owner: i64,
}

async fn world(ai: Option<FakeAi>) -> World {
    let pool = testkit::fresh_pool().await;
    for (schema, m) in [
        (auth::SCHEMA, &auth::MIGRATOR),
        (listings::SCHEMA, &listings::MIGRATOR),
        (telegram::SCHEMA, &telegram::MIGRATOR),
    ] {
        common::db::migrate_module(&pool, schema, m).await.unwrap();
    }
    let auth = AuthService::new(pool.clone(), Arc::new(NoMail), AuthConfig::default());
    let listings = ListingsService::new(pool.clone());
    let session = auth
        .sign_in_verified_email("nasser@example.com", "ناصر")
        .await
        .unwrap();
    let owner = auth.user_for_session(&session).await.unwrap().unwrap().id;
    let extractor: Option<Arc<dyn ai::LeadExtractor>> = ai.map(|a| Arc::new(a) as _);
    let bot = Bot::new(pool.clone(), auth.clone(), listings.clone(), extractor);
    World {
        bot,
        pool,
        out: Recorder::default(),
        auth,
        listings,
        owner,
    }
}

impl World {
    fn bot_pool(&self) -> sqlx::PgPool {
        self.pool.clone()
    }
    async fn say(&self, text: &str) {
        let msg = Incoming::Text {
            chat_id: CHAT,
            from_id: TG_USER,
            text: text.into(),
        };
        self.bot.handle(&self.out, msg).await.unwrap();
    }
    async fn tap(&self, data: &str) {
        let msg = Incoming::Callback {
            chat_id: CHAT,
            from_id: TG_USER,
            message_id: 101,
            callback_id: "cb".into(),
            data: data.into(),
        };
        self.bot.handle(&self.out, msg).await.unwrap();
    }
    async fn link(&self) {
        let token = self.auth.create_link(self.owner).await.unwrap();
        self.say(&format!("/start {token}")).await;
        self.out.take();
    }
    fn out_text(&self, sent: &[Out]) -> String {
        sent.iter()
            .filter_map(|o| match o {
                Out::Send { text, .. } | Out::Edit { text, .. } => Some(text.as_str()),
                Out::Answer => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
    async fn rows(&self) -> Vec<listings::Listing> {
        self.listings
            .list(self.owner, &Filter::default())
            .await
            .unwrap()
    }
}

fn plot(location: &str) -> ListingInput {
    ListingInput {
        offer_type: "أرض للبيع".into(),
        location: location.into(),
        price: "على السوم".into(),
        ..Default::default()
    }
}

// ---------- tests ----------

#[tokio::test]
async fn strangers_are_told_how_to_link_and_nothing_is_saved() {
    let w = world(Some(FakeAi(Ok(vec![plot("الملقا")])))).await;
    w.say("أرض للبيع في الملقا").await;
    assert!(w.out.last_text().contains("ربط"), "{}", w.out.last_text());
    assert!(w.rows().await.is_empty());
}

#[tokio::test]
async fn start_link_connects_the_account() {
    let w = world(None).await;
    let token = w.auth.create_link(w.owner).await.unwrap();
    w.say(&format!("/start {token}")).await;
    assert!(
        w.out.last_text().contains("تم ربط"),
        "{}",
        w.out.last_text()
    );
    assert_eq!(
        w.auth
            .user_for(Channel::Telegram, TG_USER)
            .await
            .unwrap()
            .unwrap()
            .id,
        w.owner
    );
}

#[tokio::test]
async fn ai_message_becomes_a_preview_and_is_saved_only_after_confirm() {
    let w = world(Some(FakeAi(Ok(vec![plot("الملقا")])))).await;
    w.link().await;

    w.say("للبيع أرض بالملقا على السوم").await;
    let preview = w.out.last_text();
    assert!(
        preview.contains("الملقا") && preview.contains("على السوم"),
        "{preview}"
    );
    assert!(w.rows().await.is_empty(), "nothing saved before confirm");

    let save = w.out.button("حفظ");
    w.tap(&save).await;
    let rows = w.rows().await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].location, "الملقا");
    assert_eq!(rows[0].source, "telegram");
    assert!(w.out.last_text().contains("تم الحفظ"));
    assert!(
        w.out.last_text().contains("nasser@example.com"),
        "the reply names the account it saved to: {}",
        w.out.last_text()
    );

    // Tapping save again does not duplicate.
    w.tap(&save).await;
    assert_eq!(w.rows().await.len(), 1);
}

#[tokio::test]
async fn one_message_with_two_plots_gives_two_previews() {
    let w = world(Some(FakeAi(Ok(vec![plot("الملقا"), plot("حطين")])))).await;
    w.link().await;
    w.say("قطعتين: وحدة بالملقا ووحدة بحطين").await;
    let previews = w
        .out
        .take()
        .into_iter()
        .filter(|o| {
            matches!(
                o,
                Out::Send {
                    buttons: Buttons::Inline(_),
                    ..
                }
            )
        })
        .count();
    assert_eq!(previews, 2);
}

#[tokio::test]
async fn cancel_discards_the_draft() {
    let w = world(Some(FakeAi(Ok(vec![plot("الملقا")])))).await;
    w.link().await;
    w.say("أرض بالملقا").await;
    w.tap(&w.out.button("إلغاء")).await;
    assert!(w.rows().await.is_empty());
    assert!(w.out.last_text().contains("أُلغي"));
}

#[tokio::test]
async fn editing_a_field_before_saving() {
    let w = world(Some(FakeAi(Ok(vec![plot("الملقا")])))).await;
    w.link().await;
    w.say("أرض بالملقا").await;
    w.tap(&w.out.button("تعديل")).await;
    w.tap(&w.out.button("السعر")).await;
    assert!(w.out.last_text().contains("السعر"));
    w.say("١٬٢٠٠٬٠٠٠ ريال").await;
    assert!(
        w.out.last_text().contains("1٬200٬000 ريال"),
        "{}",
        w.out.last_text()
    );
    w.tap(&w.out.button("حفظ")).await;
    assert_eq!(w.rows().await[0].price, "1٬200٬000 ريال");
}

#[tokio::test]
async fn non_listing_message_gets_a_helpful_reply() {
    let w = world(Some(FakeAi(Ok(vec![])))).await;
    w.link().await;
    w.say("السلام عليكم").await;
    assert!(
        w.out.last_text().contains("لم أجد"),
        "{}",
        w.out.last_text()
    );
}

#[tokio::test]
async fn ai_reads_are_capped_per_person_and_the_bot_says_so() {
    let mut w = world(Some(FakeAi(Ok(vec![plot("الملقا")])))).await;
    w.bot = w
        .bot
        .clone()
        .with_ai_budget(common::rate_limit::AiBudget::new(
            common::rate_limit::AiLimits {
                per_person: 2,
                per_office: 10,
                per_person_daily: 10,
                window: std::time::Duration::from_secs(600),
                day: std::time::Duration::from_secs(86_400),
            },
        ));
    w.link().await;

    w.say("للبيع أرض بالملقا").await;
    w.say("للبيع أرض بالملقا").await;
    w.out.take();
    w.say("للبيع أرض بالملقا").await;
    let sent = w.out.take();
    assert!(
        !sent
            .iter()
            .any(|o| matches!(o, Out::Send { text, .. } if text.contains("⏳"))),
        "the AI must not be called once the cap is hit: {sent:?}"
    );
    let reply = w.out_text(&sent);
    assert!(reply.contains("/new"), "{reply}");
    assert!(reply.contains("كثيرة"), "{reply}");
}

#[tokio::test]
async fn ai_failure_falls_back_to_step_by_step() {
    let w = world(Some(FakeAi(Err("bedrock down".into())))).await;
    w.link().await;
    w.say("أرض بالملقا").await;
    assert!(w.out.last_text().contains("/new"), "{}", w.out.last_text());
}

#[tokio::test]
async fn step_by_step_with_skips() {
    let w = world(None).await;
    w.link().await;
    w.say("/new").await;
    assert!(w.out.last_text().contains("نوع العرض"));
    w.say("فيلا للبيع").await; // offer_type
    for _ in 0..4 {
        w.say("⏭ تخطي").await; // plan, plot, area, frontages
    }
    w.say("حي النرجس").await; // location
    for _ in 0..4 {
        w.say("⏭ تخطي").await; // price, buyer, seller, broker
    }
    assert!(
        w.out.last_text().contains("تفاصيل إضافية"),
        "{}",
        w.out.last_text()
    );
    w.say("مصعد وتشطيب حديث").await; // details
    assert!(
        w.out.last_text().contains("التاريخ"),
        "{}",
        w.out.last_text()
    );
    w.say("اليوم").await;
    let preview = w.out.last_text();
    assert!(
        preview.contains("فيلا للبيع") && preview.contains("حي النرجس") && preview.contains("مصعد"),
        "{preview}"
    );
    w.tap(&w.out.button("حفظ")).await;
    let rows = w.rows().await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].plan_no, "");
}

#[tokio::test]
async fn last_shows_recent_rows() {
    let w = world(None).await;
    w.link().await;
    w.listings
        .create(
            &common::CurrentUser::solo(w.owner, "u@x.sa", "u"),
            plot("الملقا"),
            listings::Source::Web,
        )
        .await
        .unwrap();
    w.say("/last").await;
    assert!(w.out.last_text().contains("الملقا"));
}

#[tokio::test]
async fn another_users_draft_cannot_be_saved() {
    let w = world(Some(FakeAi(Ok(vec![plot("الملقا")])))).await;
    w.link().await;
    w.say("أرض بالملقا").await;
    let save = w.out.button("حفظ");

    // A second user links a different Telegram account and taps the first user's button.
    let s = w
        .auth
        .sign_in_verified_email("other@example.com", "x")
        .await
        .unwrap();
    let other = w.auth.user_for_session(&s).await.unwrap().unwrap();
    let token = w.auth.create_link(other.id).await.unwrap();
    let intruder = Incoming::Text {
        chat_id: 999,
        from_id: 888,
        text: format!("/start {token}"),
    };
    w.bot.handle(&w.out, intruder).await.unwrap();
    let tap = Incoming::Callback {
        chat_id: 999,
        from_id: 888,
        message_id: 1,
        callback_id: "x".into(),
        data: save,
    };
    w.bot.handle(&w.out, tap).await.unwrap();

    assert!(w.rows().await.is_empty());
    assert!(w
        .listings
        .list(other.id, &Filter::default())
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn cancelling_a_field_edit_keeps_the_draft() {
    let w = world(Some(FakeAi(Ok(vec![plot("الملقا")])))).await;
    w.link().await;
    w.say("أرض بالملقا").await;
    let save = w.out.button("حفظ");
    w.tap(&w.out.button("تعديل")).await;
    w.tap(&w.out.button("السعر")).await;
    w.say("❌ إلغاء").await;
    w.tap(&save).await;
    assert_eq!(w.rows().await.len(), 1, "draft survived the cancelled edit");
}

#[tokio::test]
async fn pasting_a_full_lead_during_the_form_hands_it_to_the_ai() {
    let w = world(Some(FakeAi(Ok(vec![plot("الملقا")])))).await;
    w.link().await;
    w.say("/new").await;
    assert!(w.out.last_text().contains("نوع العرض"));

    w.say("للبيع عمارة سكنية حي الخليج\nمساحة 875م\nدورين ونص\nمصعد راكب\nالبيع 7 مليون")
        .await;
    let preview = w.out.last_text();
    assert!(
        preview.contains("مسودة") && preview.contains("الملقا"),
        "AI draft shown, not the next form question: {preview}"
    );

    // The half-filled form is gone: a short reply is read as a new message.
    w.tap(&w.out.button("حفظ")).await;
    assert_eq!(w.rows().await.len(), 1);
}

#[tokio::test]
async fn short_answers_still_fill_the_form() {
    let w = world(Some(FakeAi(Ok(vec![plot("الملقا")])))).await;
    w.link().await;
    w.say("/new").await;
    w.say("عمارة للبيع").await;
    assert!(
        w.out.last_text().contains("رقم المخطط"),
        "{}",
        w.out.last_text()
    );
}

// ---------- WhatsApp: the same conversation on another channel ----------

const PHONE: i64 = 966_500_000_001;

impl World {
    async fn say_on(&self, out: &Recorder, from: i64, text: &str) {
        let msg = Incoming::Text {
            chat_id: from,
            from_id: from,
            text: text.into(),
        };
        self.bot.handle(out, msg).await.unwrap();
    }
}

#[tokio::test]
async fn whatsapp_strangers_are_told_to_link_from_the_account_page() {
    let w = world(Some(FakeAi(Ok(vec![plot("الملقا")])))).await;
    let wa = Recorder::on(Channel::WhatsApp);
    w.say_on(&wa, PHONE, "أرض للبيع في الملقا").await;
    let reply = wa.last_text();
    assert!(reply.contains("ربط واتساب"), "{reply}");
    assert!(!reply.contains("تيليجرام"), "{reply}");
    assert!(w.rows().await.is_empty());
}

#[tokio::test]
async fn whatsapp_link_message_connects_the_number_and_leads_are_saved_as_whatsapp() {
    let w = world(Some(FakeAi(Ok(vec![plot("الملقا")])))).await;
    let wa = Recorder::on(Channel::WhatsApp);
    let token = w.auth.create_link(w.owner).await.unwrap();
    w.say_on(&wa, PHONE, &format!("ربط {token}")).await;
    assert!(wa.last_text().contains("تم ربط"), "{}", wa.last_text());
    assert_eq!(
        w.auth
            .user_for(Channel::WhatsApp, PHONE)
            .await
            .unwrap()
            .unwrap()
            .id,
        w.owner
    );
    assert!(
        w.auth
            .user_for(Channel::Telegram, PHONE)
            .await
            .unwrap()
            .is_none(),
        "linking WhatsApp leaves Telegram alone"
    );

    w.say_on(&wa, PHONE, "للبيع أرض بالملقا على السوم").await;
    let save = wa.button("حفظ");
    let msg = Incoming::Callback {
        chat_id: PHONE,
        from_id: PHONE,
        message_id: 0,
        callback_id: String::new(),
        data: save,
    };
    w.bot.handle(&wa, msg).await.unwrap();
    let rows = w.rows().await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].source, "whatsapp");
}

#[tokio::test]
async fn a_step_by_step_entry_on_telegram_does_not_leak_into_whatsapp() {
    let w = world(None).await;
    w.link().await;
    let wa = Recorder::on(Channel::WhatsApp);
    let token = w.auth.create_link(w.owner).await.unwrap();
    // Same numeric id on both channels, on purpose.
    w.say_on(&wa, CHAT, &format!("ربط {token}")).await;

    w.say("/new").await; // Telegram now waits for the offer type.
    w.say_on(&wa, CHAT, "/last").await;
    assert!(wa.last_text().contains("لا توجد عروض"), "{}", wa.last_text());
    w.say("أرض للبيع").await;
    assert!(
        w.out.last_text().contains("رقم المخطط"),
        "Telegram flow continues: {}",
        w.out.last_text()
    );
}

#[tokio::test]
async fn someone_elses_link_does_not_move_a_linked_chat() {
    let w = world(None).await;
    w.link().await;

    let s = w
        .auth
        .sign_in_verified_email("attacker@example.com", "x")
        .await
        .unwrap();
    let attacker = w.auth.user_for_session(&s).await.unwrap().unwrap();
    let token = w.auth.create_link(attacker.id).await.unwrap();
    w.say(&format!("/start {token}")).await;

    let reply = w.out.last_text();
    assert!(reply.contains("مربوطة بحساب آخر"), "{reply}");
    assert!(!reply.contains("تم ربط"), "{reply}");
    assert_eq!(
        w.auth
            .user_for(Channel::Telegram, TG_USER)
            .await
            .unwrap()
            .unwrap()
            .id,
        w.owner
    );
}

struct NoInvites(std::sync::Mutex<String>);
#[async_trait::async_trait]
impl teams::InviteSender for NoInvites {
    async fn send_invite(&self, _: &str, _: &str, token: &str) -> Result<(), String> {
        *self.0.lock().unwrap() = token.into();
        Ok(())
    }
}

#[tokio::test]
async fn an_agents_lead_is_saved_in_their_office_and_marked_as_theirs() {
    let mut w = world(Some(FakeAi(Ok(vec![plot("الملقا")])))).await;
    let pool = w.bot_pool();
    common::db::migrate_module(&pool, teams::SCHEMA, &teams::MIGRATOR)
        .await
        .unwrap();
    let sender = Arc::new(NoInvites(std::sync::Mutex::new(String::new())));
    let teams = teams::TeamsService::new(pool, sender.clone());
    let session = w
        .auth
        .sign_in_verified_email("office@example.com", "مكتب النخبة")
        .await
        .unwrap();
    let owner = w.auth.user_for_session(&session).await.unwrap().unwrap();
    let owner = teams.place(owner).await.unwrap();
    teams.invite(&owner, "nasser@example.com").await.unwrap();
    let agent = common::CurrentUser::solo(w.owner, "nasser@example.com", "ناصر");
    let token = sender.0.lock().unwrap().clone();
    teams.accept(&agent, &token).await.unwrap();
    w.bot = w.bot.clone().with_teams(teams);
    w.link().await;

    w.say("للبيع أرض بالملقا على السوم").await;
    w.tap(&w.out.button("حفظ")).await;

    assert!(w.rows().await.is_empty(), "not in the agent's own table");
    let office = w.listings.list(owner.id, &Filter::default()).await.unwrap();
    assert_eq!(office.len(), 1);
    assert_eq!(
        (office[0].added_by, office[0].added_by_name.as_str()),
        (w.owner, "ناصر")
    );
}
