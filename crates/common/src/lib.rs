//! Shared kernel: types and helpers every module may use.
//! Nothing here knows about listings, auth or Telegram.

// Lets shared templates name `common::...` from inside this crate too.
extern crate self as common;

pub mod dates;
pub mod db;
pub mod digits;
pub mod rate_limit;
pub mod text;
pub mod ui;

/// The signed-in person, put into request extensions by the `auth` module's
/// middleware so other modules can read it without depending on `auth`.
#[derive(Clone, Debug, serde::Serialize)]
pub struct CurrentUser {
    pub id: i64,
    pub email: String,
    pub name: String,
    pub is_admin: bool,
    /// The office (tenant) this person is working in now. Everyone has a
    /// personal office whose id is their user id and may belong to others;
    /// the `teams` module sets this from their checked membership, never from
    /// the client. Listings, the website and row numbers belong to it.
    pub office: i64,
    pub role: OfficeRole,
    /// The office's name, for the top bar ("" until `teams` places them).
    pub office_name: String,
}

/// What a person may do in the office they work in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum OfficeRole {
    /// مالك المكتب: runs the office, its website and its members; edits every row.
    Owner,
    /// وسيط: sees the office's rows and adds new ones; edits only their own.
    Agent,
}

impl CurrentUser {
    /// A person working in their personal office (until `teams` places them).
    pub fn solo(id: i64, email: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id,
            email: email.into(),
            name: name.into(),
            is_admin: false,
            office: id,
            role: OfficeRole::Owner,
            office_name: String::new(),
        }
    }

    /// The same person working in `office` with `role` (as their membership says).
    pub fn in_office(self, office: i64, role: OfficeRole) -> Self {
        Self {
            office,
            role,
            ..self
        }
    }

    /// The same person with the name of the office they work in.
    pub fn with_office_name(self, office_name: impl Into<String>) -> Self {
        Self {
            office_name: office_name.into(),
            ..self
        }
    }

    pub fn is_owner(&self) -> bool {
        self.role == OfficeRole::Owner
    }

    /// Whether this person may edit or delete a row that `added_by` added.
    pub fn can_edit_row_of(&self, added_by: i64) -> bool {
        self.is_owner() || added_by == self.id
    }
}

/// Escape text for Telegram's HTML parse mode.
pub fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
