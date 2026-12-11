//! Teams module: offices with an owner (مالك المكتب) and agents (وسطاء).
//!
//! Every person owns an office whose id is their own user id. An owner
//! invites agents by email; an agent who accepts works in the owner's office
//! (its table, row numbers and website) until they leave or are removed, and
//! then returns to their own office, which kept their earlier rows.
//!
//! Public API: [`TeamsService`] (which office a person works in, invites,
//! members), [`InviteSender`], [`MailerInviteSender`], [`web`] and [`api`].
//! Owns the `teams` Postgres schema. Other modules learn a person's office
//! from `common::CurrentUser::office`, which [`web::place_in_office`] fills in.

pub mod api;
mod service;
pub mod web;

pub use service::{
    invite_email, Invite, InviteSender, JoinError, MailerInviteSender, Member, PendingInvite,
    TeamsError, TeamsService, INVITE_DAYS, MAX_PENDING_INVITES,
};

pub const SCHEMA: &str = "teams";
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");
