use std::sync::Arc;

use common::CurrentUser;
use sqlx::PgPool;

use crate::model::{Listing, ListingInput, Source, Status};

#[derive(Debug, thiserror::Error)]
pub enum ListingsError {
    #[error("{0}")]
    Invalid(&'static str),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

#[derive(Clone, Debug, Default)]
pub struct Filter {
    pub q: Option<String>,
    pub status: Option<Status>,
}

const STATUS_COUNTS_SQL: &str = "SELECT count(*) FILTER (WHERE status = 'available'),
            count(*) FILTER (WHERE status = 'reserved'),
            count(*) FILTER (WHERE status = 'sold')
     FROM listings.listings WHERE office_id = $1";

/// What the table page shows, read at one moment (see
/// [`ListingsService::table_snapshot`]).
#[derive(Debug)]
pub struct TableSnapshot {
    /// The office's version when the rows were read (they are at least this new).
    pub version: i64,
    pub rows: Vec<Listing>,
    /// How many rows match in all, when more are left after this page.
    pub matching: Option<i64>,
    pub counts: StatusCounts,
}

/// How many of an owner's rows are in each status, for the counters above the table.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StatusCounts {
    pub all: i64,
    pub available: i64,
    pub reserved: i64,
    pub sold: i64,
}

impl StatusCounts {
    /// Share of all rows in `n`, as a whole percent (0 when there are none).
    fn percent(&self, n: i64) -> i64 {
        if self.all == 0 {
            0
        } else {
            n * 100 / self.all
        }
    }

    pub fn available_pct(&self) -> i64 {
        self.percent(self.available)
    }

    pub fn reserved_pct(&self) -> i64 {
        self.percent(self.reserved)
    }

    pub fn sold_pct(&self) -> i64 {
        self.percent(self.sold)
    }
}

const COLUMNS: &str = "id, ref_no, offer_type, plan_no, plot_no, area, frontages, location, price, buyer, seller, broker, \
                       rooms, bathrooms, floors, units, income, details, listed_on, status, source, \
                       added_by, added_by_name, (extract(epoch FROM updated_at) * 1000000)::bigint AS version";

/// A row's [`Listing::version`] in SQL, for comparing with the one a form saw.
const VERSION_SQL: &str = "(extract(epoch FROM updated_at) * 1000000)::bigint";

/// What became of a save from the edit form (see [`ListingsService::update_seen`]).
#[derive(Debug)]
pub enum Update {
    Saved(Listing),
    /// Someone saved the row after the form was opened (another tab, another
    /// person); nothing was written. Holds the row as it is now.
    Changed(Listing),
    /// The row is gone (deleted elsewhere) or was never in this office.
    Gone,
    /// The row is someone else's and this person may only read it.
    NotAllowed(Listing),
}

/// Whether `row` already holds what `input` (normalized) would save.
fn same_text(row: &Listing, input: &ListingInput) -> bool {
    let saved = row.to_input();
    crate::model::FIELDS
        .iter()
        .all(|(k, _)| saved.get(k) == input.get(k))
        && saved.status == input.status
        && input.listed_on.is_none_or(|d| d == row.listed_on)
}

/// A row [`ListingsService::insert`] made now, or found already made from the same form.
enum Inserted {
    New(Listing),
    Already(Listing),
}

impl Inserted {
    fn into_row(self) -> Listing {
        match self {
            Inserted::New(l) | Inserted::Already(l) => l,
        }
    }
}

/// Told about every new row after it is saved (e.g. to send a push
/// notification). A failing listener never fails the save.
#[async_trait::async_trait]
pub trait ListingListener: Send + Sync {
    /// `listing.added_by` is the person who added it.
    async fn created(&self, listing: &Listing, source: Source) -> Result<(), String>;
}

/// The only way other modules read or write listings.
#[derive(Clone)]
pub struct ListingsService {
    pool: PgPool,
    listeners: Vec<Arc<dyn ListingListener>>,
}

impl std::fmt::Debug for ListingsService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ListingsService")
            .field("listeners", &self.listeners.len())
            .finish_non_exhaustive()
    }
}

/// Per-owner key for the advisory lock that serialises `ref_no` allocation.
fn owner_lock_key(owner: i64) -> i32 {
    // The remainder is strictly between -i32::MAX and i32::MAX, so it always fits.
    i32::try_from(owner % i64::from(i32::MAX)).unwrap_or_default()
}

/// Most rows the phone app's list and the agent site read at once.
pub const TABLE_LIMIT: i64 = 2000;

/// Rows the web table draws at a time; more load as the person scrolls.
/// A browser takes about 3 ms per row to lay the table out, so drawing all
/// 2,000 at once took seconds.
pub const PAGE_SIZE: i64 = 100;

/// `$1` search text (ILIKE pattern), `$2` status, `$3` owner.
const FILTER_SQL: &str = "office_id = $3
   AND ($1::text IS NULL OR concat_ws(' ', ref_no::text, offer_type, plan_no, plot_no, area, frontages,
        location, price, buyer, seller, broker, rooms, bathrooms, floors, units, income, details) ILIKE $1)
   AND ($2::text IS NULL OR status = $2)";

fn filter_binds(filter: &Filter) -> (Option<String>, Option<&'static str>) {
    let q = filter
        .q
        .as_deref()
        .map(|s| common::digits::to_ascii_digits(s.trim()))
        .filter(|s| !s.is_empty())
        .map(|s| {
            format!(
                "%{}%",
                s.replace('\\', "\\\\")
                    .replace('%', "\\%")
                    .replace('_', "\\_")
            )
        });
    (q, filter.status.map(Status::as_str))
}

/// The role listings are read and written as, so Postgres row-level security
/// applies (see `migrations/0005_offices.sql`).
const TENANT_ROLE: &str = "aqrgo_tenant";

/// Switches the current transaction to `office`: from here until
/// [`leave_office`] or the end of the transaction, Postgres shows and accepts
/// only that office's rows, whatever the query says.
pub async fn enter_office(conn: &mut sqlx::PgConnection, office: i64) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT set_config('app.office_id', $1, true)")
        .bind(office.to_string())
        .execute(&mut *conn)
        .await?;
    sqlx::query(&format!("SET LOCAL ROLE {TENANT_ROLE}"))
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Back to the connection's own role, for work on other modules' tables
/// later in the same transaction.
pub async fn leave_office(conn: &mut sqlx::PgConnection) -> Result<(), sqlx::Error> {
    sqlx::query("RESET ROLE").execute(&mut *conn).await?;
    sqlx::query("SELECT set_config('app.office_id', '', true)")
        .execute(&mut *conn)
        .await?;
    Ok(())
}

impl ListingsService {
    /// A transaction that sees only `office`'s rows.
    async fn office_tx(
        &self,
        office: i64,
    ) -> Result<sqlx::Transaction<'static, sqlx::Postgres>, sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        enter_office(&mut tx, office).await?;
        Ok(tx)
    }

    /// Deletes every row of a personal office (its owner's account is being deleted).
    pub async fn forget_owner(&self, owner: i64) -> Result<(), ListingsError> {
        let mut tx = self.pool.begin().await?;
        Self::forget_owner_tx(&mut tx, owner).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Deletes every row of a personal office inside an existing transaction.
    pub async fn forget_owner_tx(
        conn: &mut sqlx::PgConnection,
        owner: i64,
    ) -> Result<(), sqlx::Error> {
        enter_office(&mut *conn, owner).await?;
        sqlx::query("DELETE FROM listings.listings WHERE office_id = $1")
            .bind(owner)
            .execute(&mut *conn)
            .await?;
        leave_office(conn).await
    }

    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            listeners: Vec::new(),
        }
    }

    pub fn with_listener(mut self, listener: Arc<dyn ListingListener>) -> Self {
        self.listeners.push(listener);
        self
    }

    /// The owner's rows matching `filter`, newest first, at most
    /// [`TABLE_LIMIT`] of them (see [`Self::count`] for how many match).
    pub async fn list(&self, owner: i64, filter: &Filter) -> Result<Vec<Listing>, ListingsError> {
        self.matching(owner, filter, 0, Some(TABLE_LIMIT)).await
    }

    /// One page of the owner's rows matching `filter`, newest first:
    /// at most `limit` rows after skipping the first `offset`.
    pub async fn page(
        &self,
        owner: i64,
        filter: &Filter,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<Listing>, ListingsError> {
        self.matching(owner, filter, offset.max(0), Some(limit.max(0)))
            .await
    }

    /// Every row matching `filter`, with no cap (for the Excel export).
    pub async fn list_all(
        &self,
        owner: i64,
        filter: &Filter,
    ) -> Result<Vec<Listing>, ListingsError> {
        self.matching(owner, filter, 0, None).await
    }

    /// How many of the owner's rows match `filter`.
    pub async fn count(&self, owner: i64, filter: &Filter) -> Result<i64, ListingsError> {
        let (q, status) = filter_binds(filter);
        let mut tx = self.office_tx(owner).await?;
        let n = sqlx::query_scalar(&format!(
            "SELECT count(*) FROM listings.listings WHERE {FILTER_SQL}"
        ))
        .bind(q)
        .bind(status)
        .bind(owner)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(n)
    }

    /// The office's change counter: it moves on with every added, edited or
    /// deleted row (a database trigger, `migrations/0006_office_versions.sql`).
    /// 0 for an office that never had a row.
    pub async fn office_version(&self, office: i64) -> Result<i64, ListingsError> {
        Ok(sqlx::query_scalar(
            "SELECT COALESCE((SELECT version FROM listings.office_versions WHERE office_id = $1), 0)",
        )
        .bind(office)
        .fetch_one(&self.pool)
        .await?)
    }

    /// Everything the table page shows, read in one transaction: the office's
    /// version (read first, so the rows are at least that new), up to `limit`
    /// rows after `offset`, how many match when more are left, and the
    /// counters per status.
    pub async fn table_snapshot(
        &self,
        office: i64,
        filter: &Filter,
        offset: i64,
        limit: i64,
    ) -> Result<TableSnapshot, ListingsError> {
        let (q, status) = filter_binds(filter);
        let mut tx = self.office_tx(office).await?;
        let version: i64 = sqlx::query_scalar(
            "SELECT COALESCE((SELECT version FROM listings.office_versions WHERE office_id = $1), 0)",
        )
        .bind(office)
        .fetch_one(&mut *tx)
        .await?;
        // One row past the page says whether there is a next one.
        let mut rows = sqlx::query_as::<_, Listing>(&format!(
            "SELECT {COLUMNS} FROM listings.listings
             WHERE {FILTER_SQL}
             ORDER BY listed_on DESC, id DESC
             LIMIT $4 OFFSET $5"
        ))
        .bind(q.as_deref())
        .bind(status)
        .bind(office)
        .bind(limit.max(0).saturating_add(1))
        .bind(offset.max(0))
        .fetch_all(&mut *tx)
        .await?;
        let more = i64::try_from(rows.len()).unwrap_or(i64::MAX) > limit.max(0);
        rows.truncate(usize::try_from(limit.max(0)).unwrap_or(usize::MAX));
        let matching = if more {
            Some(
                sqlx::query_scalar(&format!(
                    "SELECT count(*) FROM listings.listings WHERE {FILTER_SQL}"
                ))
                .bind(q.as_deref())
                .bind(status)
                .bind(office)
                .fetch_one(&mut *tx)
                .await?,
            )
        } else {
            None
        };
        let (available, reserved, sold): (i64, i64, i64) = sqlx::query_as(STATUS_COUNTS_SQL)
            .bind(office)
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(TableSnapshot {
            version,
            rows,
            matching,
            counts: StatusCounts {
                all: available + reserved + sold,
                available,
                reserved,
                sold,
            },
        })
    }

    /// Counts of the owner's rows per status, ignoring any search.
    pub async fn status_counts(&self, owner: i64) -> Result<StatusCounts, ListingsError> {
        let mut tx = self.office_tx(owner).await?;
        let (available, reserved, sold): (i64, i64, i64) = sqlx::query_as(STATUS_COUNTS_SQL)
            .bind(owner)
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(StatusCounts {
            all: available + reserved + sold,
            available,
            reserved,
            sold,
        })
    }

    async fn matching(
        &self,
        owner: i64,
        filter: &Filter,
        offset: i64,
        limit: Option<i64>,
    ) -> Result<Vec<Listing>, ListingsError> {
        let (q, status) = filter_binds(filter);
        // LIMIT NULL means no limit.
        let sql = format!(
            "SELECT {COLUMNS} FROM listings.listings
             WHERE {FILTER_SQL}
             ORDER BY listed_on DESC, id DESC
             LIMIT $4 OFFSET $5"
        );
        let mut tx = self.office_tx(owner).await?;
        let rows = sqlx::query_as::<_, Listing>(&sql)
            .bind(q)
            .bind(status)
            .bind(owner)
            .bind(limit)
            .bind(offset)
            .fetch_all(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(rows)
    }

    pub async fn recent(&self, owner: i64, limit: i64) -> Result<Vec<Listing>, ListingsError> {
        let sql = format!(
            "SELECT {COLUMNS} FROM listings.listings WHERE office_id = $2 ORDER BY id DESC LIMIT $1"
        );
        let mut tx = self.office_tx(owner).await?;
        let rows = sqlx::query_as::<_, Listing>(&sql)
            .bind(limit)
            .bind(owner)
            .fetch_all(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(rows)
    }

    pub async fn get(&self, owner: i64, id: i64) -> Result<Option<Listing>, ListingsError> {
        let sql =
            format!("SELECT {COLUMNS} FROM listings.listings WHERE id = $1 AND office_id = $2");
        let mut tx = self.office_tx(owner).await?;
        let row = sqlx::query_as::<_, Listing>(&sql)
            .bind(id)
            .bind(owner)
            .fetch_optional(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(row)
    }

    /// Adds a row to `by`'s office, marked as added by them.
    pub async fn create(
        &self,
        by: &CurrentUser,
        input: ListingInput,
        source: Source,
    ) -> Result<Listing, ListingsError> {
        let mut tx = self.pool.begin().await?;
        let listing = Self::create_tx(&mut tx, by, input, source).await?;
        tx.commit().await?;
        self.notify_created(&listing, source).await;
        Ok(listing)
    }

    /// Like [`Self::create`], for a web form with a one-time `form_key`: saving
    /// the same form again (a double press, Back and Save, a retry after the
    /// connection dropped) returns the row it already made instead of a twin.
    pub async fn create_once(
        &self,
        by: &CurrentUser,
        input: ListingInput,
        source: Source,
        form_key: &str,
    ) -> Result<Listing, ListingsError> {
        let mut tx = self.pool.begin().await?;
        let listing = Self::insert(&mut tx, by, input, source, Some(form_key)).await?;
        tx.commit().await?;
        if let Inserted::New(l) = &listing {
            self.notify_created(l, source).await;
        }
        Ok(listing.into_row())
    }

    /// Inserts a listing inside an existing transaction. Caller should call
    /// [`Self::notify_created`] after committing.
    pub async fn create_tx(
        conn: &mut sqlx::PgConnection,
        by: &CurrentUser,
        input: ListingInput,
        source: Source,
    ) -> Result<Listing, ListingsError> {
        Ok(Self::insert(conn, by, input, source, None)
            .await?
            .into_row())
    }

    async fn insert(
        conn: &mut sqlx::PgConnection,
        by: &CurrentUser,
        input: ListingInput,
        source: Source,
        mut form_key: Option<&str>,
    ) -> Result<Inserted, ListingsError> {
        let i = input.normalized().map_err(ListingsError::Invalid)?;
        let sql = format!(
            "INSERT INTO listings.listings (offer_type, plan_no, plot_no, area, frontages, location, price, buyer,
                seller, broker, listed_on, status, office_id, source, rooms, bathrooms, floors, units, income, details,
                added_by, added_by_name, form_key, ref_no)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,$22,$23,
                     (SELECT COALESCE(MAX(ref_no), 0) + 1 FROM listings.listings WHERE office_id = $13))
             RETURNING {COLUMNS}"
        );
        let owner = by.office;
        // Serialise inserts per office so two saves at once (web + Telegram,
        // or two agents) never pick the same running number.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext('listings.ref_no'), $1::int)")
            .bind(owner_lock_key(owner))
            .execute(&mut *conn)
            .await?;
        enter_office(&mut *conn, owner).await?;
        if let Some(key) = form_key {
            // Under the office's lock, so two saves of one form can't both miss it.
            let made = sqlx::query_as::<_, Listing>(&format!(
                "SELECT {COLUMNS} FROM listings.listings WHERE office_id = $1 AND form_key = $2"
            ))
            .bind(owner)
            .bind(key)
            .fetch_optional(&mut *conn)
            .await?;
            match made {
                // The same form saved again with the same text: that row.
                Some(row) if same_text(&row, &i) => {
                    leave_office(conn).await?;
                    return Ok(Inserted::Already(row));
                }
                // Back to an old form and typed a different property into
                // it: that is a new row (the key stays with the first one).
                Some(_) => form_key = None,
                None => {}
            }
        }
        let listing = sqlx::query_as::<_, Listing>(&sql)
            .bind(&i.offer_type)
            .bind(&i.plan_no)
            .bind(&i.plot_no)
            .bind(&i.area)
            .bind(&i.frontages)
            .bind(&i.location)
            .bind(&i.price)
            .bind(&i.buyer)
            .bind(&i.seller)
            .bind(&i.broker)
            .bind(i.listed_on.unwrap_or_else(common::dates::today_riyadh))
            .bind(i.status.as_str())
            .bind(owner)
            .bind(source.as_str())
            .bind(&i.rooms)
            .bind(&i.bathrooms)
            .bind(&i.floors)
            .bind(&i.units)
            .bind(&i.income)
            .bind(&i.details)
            .bind(by.id)
            .bind(&by.name)
            .bind(form_key)
            .fetch_one(&mut *conn)
            .await?;
        leave_office(conn).await?;
        Ok(Inserted::New(listing))
    }

    /// Tells listeners (such as push notifications) after a listing commit succeeds.
    pub async fn notify_created(&self, listing: &Listing, source: Source) {
        for l in &self.listeners {
            if let Err(e) = l.created(listing, source).await {
                tracing::warn!(error = %e, listing = listing.id, "listing listener failed");
            }
        }
    }

    /// Changes a row in `by`'s office. Agents may change only rows they added
    /// (`None` otherwise); the owner may change any.
    pub async fn update(
        &self,
        by: &CurrentUser,
        id: i64,
        input: ListingInput,
    ) -> Result<Option<Listing>, ListingsError> {
        self.write(by, id, input, None).await
    }

    /// Like [`Self::update`], for a form that was opened when the row was at
    /// `seen` ([`Listing::version`]): if anyone saved it since, nothing is
    /// written, so a stale tab never silently undoes a newer save. `None`
    /// saves whatever the row holds now. Says what happened and why.
    pub async fn update_seen(
        &self,
        by: &CurrentUser,
        id: i64,
        input: ListingInput,
        seen: Option<i64>,
    ) -> Result<Update, ListingsError> {
        if let Some(row) = self.write(by, id, input, seen).await? {
            return Ok(Update::Saved(row));
        }
        Ok(match self.get(by.office, id).await? {
            None => Update::Gone,
            Some(row) if !by.can_edit_row_of(row.added_by) => Update::NotAllowed(row),
            Some(row) => Update::Changed(row),
        })
    }

    async fn write(
        &self,
        by: &CurrentUser,
        id: i64,
        input: ListingInput,
        seen: Option<i64>,
    ) -> Result<Option<Listing>, ListingsError> {
        let i = input.normalized().map_err(ListingsError::Invalid)?;
        let sql = format!(
            "UPDATE listings.listings SET offer_type=$2, plan_no=$3, plot_no=$4, area=$5, frontages=$6,
                location=$7, price=$8, buyer=$9, seller=$10, broker=$11, listed_on=COALESCE($12, listed_on), status=$13,
                rooms=$15, bathrooms=$16, floors=$17, units=$18, income=$19, details=$20, updated_at=now()
             WHERE id = $1 AND office_id = $14 AND ($21 OR added_by = $22)
               AND ($23::bigint IS NULL OR {VERSION_SQL} = $23)
             RETURNING {COLUMNS}"
        );
        let mut tx = self.office_tx(by.office).await?;
        let row = sqlx::query_as::<_, Listing>(&sql)
            .bind(id)
            .bind(&i.offer_type)
            .bind(&i.plan_no)
            .bind(&i.plot_no)
            .bind(&i.area)
            .bind(&i.frontages)
            .bind(&i.location)
            .bind(&i.price)
            .bind(&i.buyer)
            .bind(&i.seller)
            .bind(&i.broker)
            .bind(i.listed_on)
            .bind(i.status.as_str())
            .bind(by.office)
            .bind(&i.rooms)
            .bind(&i.bathrooms)
            .bind(&i.floors)
            .bind(&i.units)
            .bind(&i.income)
            .bind(&i.details)
            .bind(by.is_owner())
            .bind(by.id)
            .bind(seen)
            .fetch_optional(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(row)
    }

    /// Deletes a row in `by`'s office, with the same rule as [`Self::update`].
    pub async fn delete(&self, by: &CurrentUser, id: i64) -> Result<bool, ListingsError> {
        let mut tx = self.office_tx(by.office).await?;
        let r = sqlx::query(
            "DELETE FROM listings.listings
              WHERE id = $1 AND office_id = $2 AND ($3 OR added_by = $4)",
        )
        .bind(id)
        .bind(by.office)
        .bind(by.is_owner())
        .bind(by.id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(r.rows_affected() > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_lock_key_wraps_ids_into_i32() {
        assert_eq!(owner_lock_key(7), 7);
        assert_eq!(owner_lock_key(i64::from(i32::MAX)), 0);
        assert_eq!(owner_lock_key(i64::from(i32::MAX) + 5), 5);
        assert_eq!(owner_lock_key(-3), -3);
        assert_eq!(owner_lock_key(i64::MAX), 1);
    }
}
