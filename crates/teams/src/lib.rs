//! Teams module: offices with an owner (مالك المكتب) and agents (وسطاء).
//!
//! Offices are the tenants. Every person has a personal office (id = their
//! user id) and may belong to others through `memberships`, with a role in
//! each: one owner, any number of agents (invited by email). The office a
//! person works in now is kept on the server (`current_office`) and checked
//! against their memberships on every request; the client never chooses it
//! unchecked. Listings, row numbers and the website belong to the office.
//!
//! Public API: [`TeamsService`] (which office a person works in, invites,
//! members), [`InviteSender`], [`MailerInviteSender`], [`web`] and [`api`].
//! Owns the `teams` Postgres schema. Other modules learn a person's office
//! from `common::CurrentUser::office`, which [`web::place_in_office`] fills in.

pub mod api;
mod service;
pub mod web;

pub use service::{
    invite_email, Invite, InviteSender, JoinError, MailerInviteSender, Member, OfficeChoice,
    PendingInvite, SignInEmails, TeamsError, TeamsService, INVITE_DAYS, MAX_INVITES_PER_DAY,
    MAX_PENDING_INVITES,
};

pub const SCHEMA: &str = "teams";
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");
