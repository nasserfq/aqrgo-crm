//! Listings module: the property table (one row per property).
//!
//! Public API used by other modules: [`ListingsService`], [`ListingInput`],
//! [`Listing`], [`Status`], [`Source`], [`web::router`] and [`api::router`] (JSON for the mobile apps).
//! Owns the `listings` Postgres schema. Every row belongs to one office
//! (`office_id`; Postgres row-level security keeps offices apart) and remembers who added it
//! (`added_by`). Reads are scoped to the office; agents change only their own rows.

pub mod api;
mod model;
mod service;
pub mod web;

pub use model::{
    Listing, ListingInput, Source, Status, BUILDING_FIELDS, FIELDS, OFFER_TYPE_SUGGESTIONS,
};
pub use service::{
    enter_office, leave_office, Filter, ListingListener, ListingsError, ListingsService,
    StatusCounts, TableSnapshot, PAGE_SIZE, TABLE_LIMIT,
};

pub const SCHEMA: &str = "listings";
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");
