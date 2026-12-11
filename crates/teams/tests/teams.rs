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
async fn everyone_starts_as_owner_of_their_own_office() {
    let (teams, _, _) = setup().await;
    let me = teams.place(person(5, "ناصر")).await.unwrap();
    assert_eq!((me.office, me.role), (5, OfficeRole::Owner));
}

#[tokio::test]
async fn an_invited_agent_joins_the_owners_office() {
    let (teams, outbox, _) = setup().await;
    let owner = person(1, "أبو فهد");
    teams.invite(&owner, " Agent@X.sa ").await.unwrap();
    let (to, office_name, _) = outbox.last();
    assert_eq!(to, "agent@x.sa");
    assert_eq!(office_name, "مكتب أبو فهد");

    let agent = person(2, "سالم");
    let invite = teams
        .invite_for(&outbox.last_token())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(invite.office_name, "مكتب أبو فهد");
    teams.accept(&agent, &outbox.last_token()).await.unwrap();

    let placed = teams.place(agent).await.unwrap();
    assert_eq!((placed.office, placed.role), (1, OfficeRole::Agent));
    let members = teams.members(1).await.unwrap();
    assert_eq!(members.len(), 1);
    assert_eq!((members[0].user_id, members[0].name.as_str()), (2, "سالم"));
}

#[tokio::test]
async fn an_invite_link_works_once() {
    let (teams, outbox, _) = setup().await;
    teams.invite(&person(1, "أ"), "a@x.sa").await.unwrap();
    let token = outbox.last_token();
    teams.accept(&person(2, "ب"), &token).await.unwrap();
    assert!(matches!(
        teams.accept(&person(3, "ج"), &token).await,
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
    teams.invite(&person(1, "أ"), "a@x.sa").await.unwrap();
    sqlx::query("UPDATE teams.invites SET created_at = now() - interval '8 days', expires_at = now() - interval '1 day'")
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
async fn only_owners_invite_and_not_themselves() {
    let (teams, outbox, _) = setup().await;
    let owner = person(1, "أ");
    assert!(matches!(
        teams.invite(&owner, "u1@x.sa").await,
        Err(TeamsError::SelfInvite)
    ));
    assert!(matches!(
        teams.invite(&owner, "not-an-email").await,
        Err(TeamsError::InvalidEmail)
    ));

    teams.invite(&owner, "a@x.sa").await.unwrap();
    teams
        .accept(&person(2, "ب"), &outbox.last_token())
        .await
        .unwrap();
    let agent = teams.place(person(2, "ب")).await.unwrap();
    assert!(matches!(
        teams.invite(&agent, "c@x.sa").await,
        Err(TeamsError::NotOwner)
    ));
}

#[tokio::test]
async fn a_person_works_in_one_office_at_a_time() {
    let (teams, outbox, _) = setup().await;
    teams.invite(&person(1, "أ"), "b@x.sa").await.unwrap();
    teams
        .accept(&person(2, "ب"), &outbox.last_token())
        .await
        .unwrap();

    // Agent 2 must leave office 1 before joining office 3.
    teams.invite(&person(3, "ج"), "b@x.sa").await.unwrap();
    let second = outbox.last_token();
    assert!(matches!(
        teams.accept(&person(2, "ب"), &second).await,
        Err(JoinError::AlreadyInAnOffice)
    ));

    // An owner whose office has agents can't join another office either.
    assert!(matches!(
        teams.accept(&person(1, "أ"), &second).await,
        Err(JoinError::OwnOfficeHasAgents)
    ));

    // Nor accept an invite to their own office.
    teams.invite(&person(3, "ج"), "c@x.sa").await.unwrap();
    assert!(matches!(
        teams.accept(&person(3, "ج"), &outbox.last_token()).await,
        Err(JoinError::OwnOffice)
    ));

    let agent = teams.place(person(2, "ب")).await.unwrap();
    teams.leave(&agent).await.unwrap();
    teams.accept(&person(2, "ب"), &second).await.unwrap();
    assert_eq!(teams.place(person(2, "ب")).await.unwrap().office, 3);
}

#[tokio::test]
async fn leaving_or_being_removed_returns_the_agent_to_their_own_office() {
    let (teams, outbox, _) = setup().await;
    let owner = person(1, "أ");
    for (id, email) in [(2, "b@x.sa"), (3, "c@x.sa")] {
        teams.invite(&owner, email).await.unwrap();
        teams
            .accept(&person(id, "x"), &outbox.last_token())
            .await
            .unwrap();
    }
    let two = teams.place(person(2, "x")).await.unwrap();
    teams.leave(&two).await.unwrap();
    assert_eq!(teams.place(person(2, "x")).await.unwrap().office, 2);

    // Only the owner removes, and only their own agents.
    let three = teams.place(person(3, "x")).await.unwrap();
    assert!(matches!(
        teams.remove(&three, 3).await,
        Err(TeamsError::NotOwner)
    ));
    assert!(!teams.remove(&person(9, "x"), 3).await.unwrap());
    assert!(teams.remove(&owner, 3).await.unwrap());
    let back = teams.place(person(3, "x")).await.unwrap();
    assert_eq!((back.office, back.role), (3, OfficeRole::Owner));
    assert!(teams.members(1).await.unwrap().is_empty());
}

#[tokio::test]
async fn owners_see_and_cancel_pending_invites() {
    let (teams, _, _) = setup().await;
    let owner = person(1, "أ");
    teams.invite(&owner, "a@x.sa").await.unwrap();
    teams.invite(&owner, "b@x.sa").await.unwrap();
    // Inviting the same email again replaces the old invite.
    teams.invite(&owner, "a@x.sa").await.unwrap();
    let pending = teams.pending_invites(1).await.unwrap();
    assert_eq!(pending.len(), 2);

    let id = pending.iter().find(|i| i.email == "b@x.sa").unwrap().id;
    assert!(!teams.cancel_invite(&person(9, "x"), id).await.unwrap());
    assert!(teams.cancel_invite(&owner, id).await.unwrap());
    assert_eq!(teams.pending_invites(1).await.unwrap().len(), 1);
}

#[tokio::test]
async fn an_office_has_at_most_twenty_pending_invites() {
    let (teams, _, _) = setup().await;
    let owner = person(1, "أ");
    for i in 0..20 {
        teams.invite(&owner, &format!("a{i}@x.sa")).await.unwrap();
    }
    assert!(matches!(
        teams.invite(&owner, "late@x.sa").await,
        Err(TeamsError::TooManyInvites)
    ));
}

#[tokio::test]
async fn deleting_an_account_ends_its_membership() {
    let (teams, outbox, pool) = setup().await;
    teams.invite(&person(1, "أ"), "b@x.sa").await.unwrap();
    teams
        .accept(&person(2, "ب"), &outbox.last_token())
        .await
        .unwrap();
    assert!(teams.has_agents(1).await.unwrap());

    let mut conn = pool.acquire().await.unwrap();
    TeamsService::forget_user_tx(&mut conn, 2).await.unwrap();
    assert!(!teams.has_agents(1).await.unwrap());
}
