//! Shared kernel: types and helpers every module may use.
//! Nothing here knows about listings, auth or Telegram.

pub mod dates;
pub mod db;
pub mod digits;
pub mod rate_limit;
pub mod ui;

/// The signed-in person, put into request extensions by the `auth` module's
/// middleware so other modules can read it without depending on `auth`.
#[derive(Clone, Debug, serde::Serialize)]
pub struct CurrentUser {
    pub id: i64,
    pub email: String,
    pub name: String,
    pub is_admin: bool,
    /// The office (team) whose table this person works in. Every person has
    /// their own office whose id is their own user id; an agent who joined
    /// someone else's office works in that one instead (the `teams` module
    /// fills this in). Listings, the website and row numbers belong to it.
    pub office: i64,
    pub role: OfficeRole,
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
    /// A person working in their own office (everyone, until they join another).
    pub fn solo(id: i64, email: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id,
            email: email.into(),
            name: name.into(),
            is_admin: false,
            office: id,
            role: OfficeRole::Owner,
        }
    }

    /// The same person working as an agent in `office`.
    pub fn in_office(self, office: i64) -> Self {
        let role = if office == self.id {
            OfficeRole::Owner
        } else {
            OfficeRole::Agent
        };
        Self {
            office,
            role,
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
