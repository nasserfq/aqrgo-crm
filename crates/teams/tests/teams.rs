#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test: a failed step should fail the test"
)]

use std::sync::{Arc, Mutex};

use common::{CurrentUser, OfficeRole};
use teams::{InviteSender, JoinError, TeamsError, TeamsService};

/// Collects invite emails instead of sending them: (to, office name, link token).
#[derive(Default, Clone)]
struct Outbox(Arc<Mutex<Vec<(String, String, String)>>>);

#[async_trait::async_trait]
impl InviteSender for Outbox {
    async fn send_invite(&self, to: &str, office_name: &str, token: &str) -> Result<(), String> {
        self.0
            .lock()
            .unwrap()
            .push((to.into(), office_name.into(), token.into()));
        Ok(())
    }
}

impl Outbox {
    fn last_token(&self) -> String {
        self.0
            .lock()
            .unwrap()
            .last()
            .expect("an invite was sent")
            .2
            .clone()
    }
    fn last(&self) -> (String, String, String) {
        self.0
            .lock()
            .unwrap()
            .last()
            .expect("an invite was sent")
            .clone()
    }
}

async fn setup() -> (TeamsService, Outbox, sqlx::PgPool) {
    let pool = testkit::fresh_pool().await;
    common::db::migrate_module(&pool, teams::SCHEMA, &teams::MIGRATOR)
        .await
        .unwrap();
    let outbox = Outbox::default();
    (
        TeamsService::new(pool.clone(), Arc::new(outbox.clone())),
        outbox,
        pool,
    )
}

fn person(id: i64, name: &str) -> CurrentUser {
    CurrentUser::solo(id, format!("u{id}@x.sa"), name)
}

#[tokio::test]
async fn everyone_starts_as_owner_of_their_personal_office() {
    let (teams, _, _) = setup().await;
    let me = teams.place(person(5, "ناصر")).await.unwrap();
    assert_eq!((me.office, me.role), (5, OfficeRole::Owner));
    let offices = teams.offices_of(5).await.unwrap();
    assert_eq!(offices.len(), 1);
    assert_eq!((offices[0].id, offices[0].name.as_str()), (5, "مكتب ناصر"));
}

/// Owner 1 invites `email`; person `id` accepts. Returns the agent, placed.
async fn join(teams: &TeamsService, outbox: &Outbox, owner: &CurrentUser, id: i64) -> CurrentUser {
    teams.place(owner.clone()).await.unwrap();
    teams.invite(owner, &format!("u{id}@x.sa")).await.unwrap();
    let agent = teams
        .place(person(id, &format!("وسيط {id}")))
        .await
        .unwrap();
    teams.accept(&agent, &outbox.last_token()).await.unwrap();
    teams
        .place(person(id, &format!("وسيط {id}")))
        .await
        .unwrap()
}

#[tokio::test]
async fn an_invited_agent_joins_and_starts_working_in_that_office() {
    let (teams, outbox, _) = setup().await;
    let owner = teams.place(person(1, "أبو فهد")).await.unwrap();
    teams.invite(&owner, " U2@X.sa ").await.unwrap();
    let (to, office_name, _) = outbox.last();
    assert_eq!(
        (to.as_str(), office_name.as_str()),
        ("u2@x.sa", "مكتب أبو فهد")
    );
    let invite = teams
        .invite_for(&outbox.last_token())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(invite.office_name, "مكتب أبو فهد");

    let agent = teams.place(person(2, "سالم")).await.unwrap();
    teams.accept(&agent, &outbox.last_token()).await.unwrap();
    let placed = teams.place(person(2, "سالم")).await.unwrap();
    assert_eq!((placed.office, placed.role), (1, OfficeRole::Agent));

    let members = teams.members(1).await.unwrap();
    let roles: Vec<_> = members.iter().map(|m| (m.user_id, m.role)).collect();
    assert_eq!(roles, vec![(1, OfficeRole::Owner), (2, OfficeRole::Agent)]);
}

#[tokio::test]
async fn a_person_belongs_to_several_offices_and_switches_between_them() {
    let (teams, outbox, _) = setup().await;
    let one = person(1, "أ");
    let three = person(3, "ج");
    join(&teams, &outbox, &one, 2).await;
    join(&teams, &outbox, &three, 2).await;

    let mine: Vec<_> = teams
        .offices_of(2)
        .await
        .unwrap()
        .into_iter()
        .map(|o| (o.id, o.role))
        .collect();
    assert_eq!(
        mine,
        vec![
            (1, OfficeRole::Agent),
            (2, OfficeRole::Owner),
            (3, OfficeRole::Agent)
        ]
    );
    assert_eq!(
        teams.place(person(2, "ب")).await.unwrap().office,
        3,
        "the latest office joined"
    );

    teams.switch(&person(2, "ب"), 1).await.unwrap();
    assert_eq!(teams.place(person(2, "ب")).await.unwrap().office, 1);
    teams.switch(&person(2, "ب"), 2).await.unwrap();
    let home = teams.place(person(2, "ب")).await.unwrap();
    assert_eq!((home.office, home.role), (2, OfficeRole::Owner));
}

#[tokio::test]
async fn switching_to_an_office_you_dont_belong_to_is_refused() {
    let (teams, _, _) = setup().await;
    teams.place(person(1, "أ")).await.unwrap();
    teams.place(person(2, "ب")).await.unwrap();
    assert!(matches!(
        teams.switch(&person(2, "ب"), 1).await,
        Err(TeamsError::NotMember)
    ));
    assert!(matches!(
        teams.switch(&person(2, "ب"), 999).await,
        Err(TeamsError::NotMember)
    ));
    assert_eq!(teams.place(person(2, "ب")).await.unwrap().office, 2);
}

#[tokio::test]
async fn an_invite_link_works_once() {
    let (teams, outbox, _) = setup().await;
    let owner = teams.place(person(1, "أ")).await.unwrap();
    teams.invite(&owner, "u2@x.sa").await.unwrap();
    let token = outbox.last_token();
    teams.accept(&person(2, "ب"), &token).await.unwrap();
    assert!(matches!(
        teams.accept(&person(2, "ب"), &token).await,
        Err(JoinError::InvalidInvite)
    ));
    assert!(matches!(
        teams.accept(&person(3, "ج"), "made-up").await,
        Err(JoinError::InvalidInvite)
    ));
}

#[tokio::test]
async fn an_invite_expires_after_seven_days() {
    let (teams, outbox, pool) = setup().await;
    let owner = teams.place(person(1, "أ")).await.unwrap();
    teams.invite(&owner, "u2@x.sa").await.unwrap();
    sqlx::query("UPDATE teams.invites SET expires_at = now() - interval '1 day'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(teams
        .invite_for(&outbox.last_token())
        .await
        .unwrap()
        .is_none());
    assert!(matches!(
        teams.accept(&person(2, "ب"), &outbox.last_token()).await,
        Err(JoinError::InvalidInvite)
    ));
}

#[tokio::test]
async fn joining_an_office_twice_or_your_own_is_refused() {
    let (teams, outbox, _) = setup().await;
    let owner = teams.place(person(1, "أ")).await.unwrap();
    join(&teams, &outbox, &owner, 2).await;
    teams.invite(&owner, "u2@x.sa").await.unwrap();
    assert!(matches!(
        teams.accept(&person(2, "ب"), &outbox.last_token()).await,
        Err(JoinError::AlreadyMember)
    ));
}

#[tokio::test]
async fn only_owners_invite_and_not_themselves() {
    let (teams, outbox, _) = setup().await;
    let owner = teams.place(person(1, "أ")).await.unwrap();
    assert!(matches!(
        teams.invite(&owner, "u1@x.sa").await,
        Err(TeamsError::SelfInvite)
    ));
    assert!(matches!(
        teams.invite(&owner, "not-an-email").await,
        Err(TeamsError::InvalidEmail)
    ));
    let agent = join(&teams, &outbox, &owner, 2).await;
    assert!(matches!(
        teams.invite(&agent, "c@x.sa").await,
        Err(TeamsError::NotOwner)
    ));
}

#[tokio::test]
async fn leaving_or_being_removed_sends_the_agent_back_to_their_personal_office() {
    let (teams, outbox, _) = setup().await;
    let owner = teams.place(person(1, "أ")).await.unwrap();
    let two = join(&teams, &outbox, &owner, 2).await;
    let three = join(&teams, &outbox, &owner, 3).await;

    teams.leave(&two).await.unwrap();
    assert_eq!(teams.place(person(2, "x")).await.unwrap().office, 2);
    assert!(matches!(
        teams.leave(&owner).await,
        Err(TeamsError::OwnerCannotLeave)
    ));

    assert!(matches!(
        teams.remove(&three, 3).await,
        Err(TeamsError::NotOwner)
    ));
    let stranger = teams.place(person(9, "x")).await.unwrap();
    assert!(!teams.remove(&stranger, 3).await.unwrap());
    assert!(
        !teams.remove(&owner, 1).await.unwrap(),
        "the owner can't remove themselves"
    );
    assert!(teams.remove(&owner, 3).await.unwrap());
    let back = teams.place(person(3, "x")).await.unwrap();
    assert_eq!((back.office, back.role), (3, OfficeRole::Owner));
    assert_eq!(
        teams.members(1).await.unwrap().len(),
        1,
        "only the owner is left"
    );
}

#[tokio::test]
async fn owners_see_and_cancel_pending_invites() {
    let (teams, _, _) = setup().await;
    let owner = teams.place(person(1, "أ")).await.unwrap();
    teams.invite(&owner, "a@x.sa").await.unwrap();
    teams.invite(&owner, "b@x.sa").await.unwrap();
    // Inviting the same email again replaces the old invite.
    teams.invite(&owner, "a@x.sa").await.unwrap();
    let pending = teams.pending_invites(1).await.unwrap();
    assert_eq!(pending.len(), 2);

    let id = pending.iter().find(|i| i.email == "b@x.sa").unwrap().id;
    let stranger = teams.place(person(9, "x")).await.unwrap();
    assert!(!teams.cancel_invite(&stranger, id).await.unwrap());
    assert!(teams.cancel_invite(&owner, id).await.unwrap());
    assert_eq!(teams.pending_invites(1).await.unwrap().len(), 1);
}

#[tokio::test]
async fn an_office_has_at_most_twenty_pending_invites() {
    let (teams, _, _) = setup().await;
    let owner = teams.place(person(1, "أ")).await.unwrap();
    for i in 0..20 {
        teams.invite(&owner, &format!("a{i}@x.sa")).await.unwrap();
    }
    assert!(matches!(
        teams.invite(&owner, "late@x.sa").await,
        Err(TeamsError::TooManyInvites)
    ));
}

#[tokio::test]
async fn deleting_an_account_ends_its_memberships_and_its_office() {
    let (teams, outbox, pool) = setup().await;
    let owner = teams.place(person(1, "أ")).await.unwrap();
    join(&teams, &outbox, &owner, 2).await;
    assert!(teams.has_agents(1).await.unwrap());
    assert!(!teams.has_agents(2).await.unwrap());

    let mut conn = pool.acquire().await.unwrap();
    TeamsService::forget_user_tx(&mut conn, 2).await.unwrap();
    assert!(!teams.has_agents(1).await.unwrap());
    let offices: i64 = sqlx::query_scalar("SELECT count(*) FROM teams.offices WHERE id = 2")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(offices, 0);
}

#[tokio::test]
async fn the_retention_sweep_forgets_old_invites_but_keeps_waiting_ones() {
    let (teams, _outbox, pool) = setup().await;
    let owner = teams.place(person(1, "أبو فهد")).await.unwrap();
    teams.invite(&owner, "old@x.sa").await.unwrap();
    teams.invite(&owner, "new@x.sa").await.unwrap();
    sqlx::query(
        "UPDATE teams.invites SET expires_at = now() - interval '31 days' WHERE email = 'old@x.sa'",
    )
    .execute(&pool)
    .await
    .unwrap();

    teams.cleanup().await.unwrap();

    let left: Vec<String> = sqlx::query_scalar("SELECT email FROM teams.invites")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(left, vec!["new@x.sa".to_string()]);
}

#[tokio::test]
async fn an_invite_only_works_for_the_email_it_was_sent_to() {
    let (teams, outbox, _) = setup().await;
    let owner = teams.place(person(1, "أ")).await.unwrap();
    teams.invite(&owner, "u2@x.sa").await.unwrap();
    let token = outbox.last_token();
    // Someone else who got hold of the link can't use it...
    assert!(matches!(
        teams.accept(&person(3, "ج"), &token).await,
        Err(JoinError::WrongAccount)
    ));
    assert_eq!(teams.place(person(3, "ج")).await.unwrap().office, 3);
    assert_eq!(teams.members(1).await.unwrap().len(), 1);
    // ...and it still works for the person it was meant for.
    teams.accept(&person(2, "ب"), &token).await.unwrap();
    assert_eq!(teams.place(person(2, "ب")).await.unwrap().office, 1);
}

/// Sign-in addresses linked to one account (like an Apple relay address).
struct Aliases;

#[async_trait::async_trait]
impl teams::SignInEmails for Aliases {
    async fn other_sign_in_emails(&self, user_id: i64) -> Result<Vec<String>, String> {
        Ok(if user_id == 2 {
            vec!["relay@privaterelay.appleid.com".into()]
        } else {
            vec![]
        })
    }
}

#[tokio::test]
async fn an_invite_to_a_linked_sign_in_email_works() {
    let (teams, outbox, _) = setup().await;
    let teams = teams.with_sign_in_emails(Arc::new(Aliases));
    let owner = teams.place(person(1, "أ")).await.unwrap();
    teams
        .invite(&owner, "Relay@PrivateRelay.AppleID.com")
        .await
        .unwrap();
    teams
        .accept(&person(2, "ب"), &outbox.last_token())
        .await
        .unwrap();
    assert_eq!(teams.place(person(2, "ب")).await.unwrap().office, 1);
}

#[tokio::test]
async fn re_inviting_or_cancelling_does_not_get_past_the_daily_send_limit() {
    let (teams, outbox, _) = setup().await;
    let owner = teams.place(person(1, "أ")).await.unwrap();
    for _ in 0..teams::MAX_INVITES_PER_DAY {
        teams.invite(&owner, "same@x.sa").await.unwrap();
    }
    assert!(matches!(
        teams.invite(&owner, "same@x.sa").await,
        Err(TeamsError::TooManyToday)
    ));
    // Cancelling frees a pending slot but not the day's sending budget.
    let id = teams.pending_invites(1).await.unwrap()[0].id;
    assert!(teams.cancel_invite(&owner, id).await.unwrap());
    assert!(matches!(
        teams.invite(&owner, "other@x.sa").await,
        Err(TeamsError::TooManyToday)
    ));
    let sent = outbox.0.lock().unwrap().len();
    assert_eq!(sent, usize::try_from(teams::MAX_INVITES_PER_DAY).unwrap());
}

#[tokio::test]
async fn an_invite_accepted_during_an_account_deletion_waits_for_it() {
    let (teams, outbox, pool) = setup().await;
    let owner = teams.place(person(1, "أ")).await.unwrap();
    teams.place(person(2, "ب")).await.unwrap();
    teams.invite(&owner, "u2@x.sa").await.unwrap();
    let token = outbox.last_token();

    // The owner's deletion checks for agents under the office's lock...
    let mut tx = pool.begin().await.unwrap();
    assert!(!TeamsService::lock_office_tx(&mut tx, 1).await.unwrap());

    // ...so the invite accepted at that moment has to wait for it.
    let joining = {
        let teams = teams.clone();
        tokio::spawn(async move { teams.accept(&person(2, "ب"), &token).await })
    };
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(!joining.is_finished(), "accept waits for the deletion");

    TeamsService::forget_user_tx(&mut tx, 1).await.unwrap();
    tx.commit().await.unwrap();

    // The office is gone, so the invite no longer works, and the would-be
    // agent stays safely in their own office.
    let joined = joining.await.unwrap();
    assert!(
        matches!(joined, Err(JoinError::InvalidInvite)),
        "{joined:?}"
    );
    assert_eq!(teams.place(person(2, "ب")).await.unwrap().office, 2);
}

#[tokio::test]
async fn an_agent_who_joined_first_is_seen_by_the_deletion_check() {
    let (teams, outbox, pool) = setup().await;
    let owner = teams.place(person(1, "أ")).await.unwrap();
    join(&teams, &outbox, &owner, 2).await;
    let mut tx = pool.begin().await.unwrap();
    assert!(TeamsService::lock_office_tx(&mut tx, 1).await.unwrap());
}
