//! Server-rendered pages for the listings table. Expects `auth` middleware
//! to have put a `common::CurrentUser` into the request extensions.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use askama::Template;
use axum::{
    extract::{Path, Query, State},
    http::{header, StatusCode},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
    Extension, Form, Router,
};
use chrono::NaiveDate;
use common::{ui::Nav, CurrentUser};
use serde::Deserialize;

use crate::{
    field_max, is_long_field, Filter, Listing, ListingInput, ListingsError, ListingsService,
    Source, Status, Update, FIELDS, OFFER_TYPE_SUGGESTIONS,
};

pub fn router(service: ListingsService) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/rows", get(rows))
        .route("/export.csv", get(export_csv))
        .route("/listings/new", get(new_form).post(create))
        .route("/listings/{id}", get(edit_form).post(update))
        .route("/listings/{id}/delete", post(delete))
        .layer(Extension(TableCache::default()))
        .with_state(service)
}

#[derive(Deserialize, Default)]
struct FilterQuery {
    q: Option<String>,
    status: Option<String>,
    /// Rows already drawn, when the table asks for the next page. Read as
    /// text so a broken link (`?offset=abc`) shows the first page, not a
    /// parser error.
    offset: Option<String>,
}

impl FilterQuery {
    fn offset(&self) -> i64 {
        self.offset
            .as_deref()
            .and_then(|o| o.trim().parse::<i64>().ok())
            .unwrap_or(0)
            .max(0)
    }

    fn to_filter(&self) -> Filter {
        Filter {
            q: self.q.clone().filter(|s| !s.trim().is_empty()),
            status: self.status.as_deref().and_then(Status::parse),
        }
    }

    /// Whether a search or status filter is narrowing the table.
    fn is_filtered(&self) -> bool {
        let f = self.to_filter();
        f.q.is_some() || f.status.is_some()
    }

    /// Where the table's next page comes from: the same search, `offset` rows in.
    fn next_page_url(&self, offset: i64) -> String {
        let f = self.to_filter();
        let mut query = form_urlencoded::Serializer::new(String::new());
        if let Some(q) = &f.q {
            query.append_pair("q", q);
        }
        if let Some(st) = f.status {
            query.append_pair("status", st.as_str());
        }
        query.append_pair("offset", &offset.to_string());
        format!("/rows?{}", query.finish())
    }
}

#[derive(Template)]
#[template(path = "index.html")]
struct IndexPage<'a> {
    user: CurrentUser,
    nav: Nav,
    /// The table's rows, already built (and shared by the whole office; see
    /// [`TableCache`]). Only the page around them is built per person.
    rows_html: &'a str,
    /// Rows matching the search, in all.
    total: i64,
    q: String,
    status: String,
    statuses: [Status; 3],
    fields: &'static [(&'static str, &'static str)],
    filtered: bool,
    counts: crate::StatusCounts,
}

#[derive(Template)]
#[template(path = "rows.html")]
struct RowsPartial {
    listings: Vec<Listing>,
    total: i64,
    shown: i64,
    more_url: Option<String>,
    first_page: bool,
    filtered: bool,
    office: i64,
}

#[derive(Template)]
#[template(path = "form.html")]
struct FormPage {
    user: CurrentUser,
    nav: Nav,
    id: Option<i64>,
    number: String,
    input: ListingInput,
    date_value: String,
    date_label: String,
    error: Option<String>,
    statuses: [Status; 3],
    suggestions: &'static [&'static str],
    /// Who added the row, when it wasn't this person (shown above the form).
    added_by_name: Option<String>,
    /// Agents see other agents' rows read-only.
    editable: bool,
    /// The paste box on a new row's form: the lead text as pasted.
    paste: String,
    /// What reading the paste found, or why it couldn't.
    paste_note: Option<String>,
    paste_error: Option<String>,
    /// A new row's one-time key: saving the same form twice makes one row.
    form_key: String,
    /// The version of the row the edit form shows (see [`Listing::version`]).
    seen: Option<i64>,
    /// When a newer save stopped this one: what that save holds, by label,
    /// where it differs from what was typed here.
    saved_now: Vec<(&'static str, String)>,
}

impl FormPage {
    fn new(
        user: CurrentUser,
        id: Option<i64>,
        number: String,
        input: ListingInput,
        error: Option<String>,
    ) -> Self {
        let date = input.listed_on.unwrap_or_else(common::dates::today_riyadh);
        Self {
            user,
            nav: Nav::Listings,
            id,
            number,
            date_value: date.format("%Y-%m-%d").to_string(),
            date_label: common::dates::full_ar_display(date),
            input,
            error,
            statuses: Status::ALL,
            suggestions: OFFER_TYPE_SUGGESTIONS,
            added_by_name: None,
            editable: true,
            paste: String::new(),
            paste_note: None,
            paste_error: None,
            form_key: if id.is_none() {
                new_form_key()
            } else {
                String::new()
            },
            seen: None,
            saved_now: Vec::new(),
        }
    }

    /// The form for an existing row: read-only for an agent when someone else added it.
    fn for_row(user: CurrentUser, l: &Listing, input: ListingInput, error: Option<String>) -> Self {
        let editable = user.can_edit_row_of(l.added_by);
        let added_by_name =
            (l.added_by != user.id && !l.added_by_name.is_empty()).then(|| l.added_by_name.clone());
        Self {
            added_by_name,
            editable,
            seen: Some(l.version),
            ..Self::new(user, Some(l.id), l.number(), input, error)
        }
    }

    /// The form's fields in titled groups, so a long form reads in steps.
    fn sections(&self) -> Vec<(&'static str, Vec<(&'static str, &'static str)>)> {
        form_sections()
    }

    fn is_multiline(&self, key: &str) -> bool {
        is_long_field(key)
    }

    fn max_chars(&self, key: &str) -> usize {
        field_max(key)
    }
}

/// A random one-time key for a new-row form.
fn new_form_key() -> String {
    use rand::{distributions::Alphanumeric, Rng};
    rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(24)
        .map(char::from)
        .collect()
}

/// A row id from the address, or `None` for anything that isn't one
/// (`/listings/abc`, an overflowing number, zero or less).
fn row_id(raw: &str) -> Option<i64> {
    raw.parse::<i64>().ok().filter(|id| *id > 0)
}

/// The Arabic "not found" page, for a broken row address.
fn not_found() -> Response {
    (StatusCode::NOT_FOUND, Html(common::ui::not_found_html())).into_response()
}

/// The listing form's groups: (title, keys). Every key in [`FIELDS`] is in exactly one.
const FORM_SECTIONS: &[(&str, &[&str])] = &[
    (
        "العقار",
        &[
            "offer_type",
            "location",
            "plan_no",
            "plot_no",
            "area",
            "price",
            "frontages",
        ],
    ),
    ("الأطراف", &["seller", "buyer", "broker"]),
    (
        "تفاصيل المبنى",
        &["rooms", "bathrooms", "floors", "units", "income", "details"],
    ),
];

fn form_sections() -> Vec<(&'static str, Vec<(&'static str, &'static str)>)> {
    FORM_SECTIONS
        .iter()
        .map(|(title, keys)| {
            let fields = keys
                .iter()
                .filter_map(|k| FIELDS.iter().find(|(key, _)| key == k).copied())
                .collect();
            (*title, fields)
        })
        .collect()
}

/// Error shown to the browser. Database details are only logged.
struct WebError(StatusCode, String);

impl From<ListingsError> for WebError {
    fn from(e: ListingsError) -> Self {
        tracing::error!(error = %e, "listings error");
        WebError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "حدث خطأ، حاول مرة أخرى".into(),
        )
    }
}

impl IntoResponse for WebError {
    fn into_response(self) -> Response {
        (self.0, Html(format!("<!doctype html><html dir=rtl lang=ar><body style='font-family:sans-serif;padding:2rem'><p>{}</p><a href='/'>العودة</a></body></html>", self.1))).into_response()
    }
}

fn page<T: Template>(t: &T) -> Result<Html<String>, WebError> {
    common::ui::render(t).map(Html).map_err(|e| {
        tracing::error!(error = %e);
        WebError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "خطأ في عرض الصفحة".into(),
        )
    })
}

async fn index(
    State(svc): State<ListingsService>,
    Extension(cache): Extension<TableCache>,
    Extension(user): Extension<CurrentUser>,
    Query(fq): Query<FilterQuery>,
) -> Result<Html<String>, WebError> {
    let table = built_table(&svc, &cache, user.office, &fq).await?;
    page(&IndexPage {
        user,
        nav: Nav::Listings,
        rows_html: &table.rows_html,
        total: table.total,
        q: fq.q.clone().unwrap_or_default(),
        status: fq.status.clone().unwrap_or_default(),
        statuses: Status::ALL,
        fields: FIELDS,
        filtered: fq.is_filtered(),
        counts: table.counts,
    })
}

async fn rows(
    State(svc): State<ListingsService>,
    Extension(cache): Extension<TableCache>,
    Extension(user): Extension<CurrentUser>,
    Query(fq): Query<FilterQuery>,
) -> Result<Html<String>, WebError> {
    let table = built_table(&svc, &cache, user.office, &fq).await?;
    Ok(Html(table.rows_html.clone()))
}

/// One page of the table's rows, built: the same for everyone in the office.
#[derive(Debug)]
struct BuiltTable {
    /// The office's version these rows were read at.
    version: i64,
    built_at: Instant,
    rows_html: String,
    total: i64,
    counts: crate::StatusCounts,
}

/// How long a built table may be reused at most, even while its office's
/// version is unchanged (a safety net; changes already clear it at once).
const TABLE_CACHE_TTL: Duration = Duration::from_secs(600);
/// Built tables kept at most (about 150 KB each for a full page).
const TABLE_CACHE_ENTRIES: usize = 512;

/// The table page's rows, built once per office and reused for everyone in
/// it until a row in that office is added, edited or deleted. Each request
/// still reads the office's version from the database first, so a change
/// shows on the very next load. Searches are not kept (each is different);
/// the plain table, its status filters and its later pages are.
#[derive(Clone, Debug, Default)]
struct TableCache {
    entries: Arc<Mutex<HashMap<TableKey, Arc<BuiltTable>>>>,
}

/// (office, status filter, rows skipped).
type TableKey = (i64, Option<Status>, i64);

impl TableCache {
    fn get(&self, key: &TableKey, version: i64) -> Option<Arc<BuiltTable>> {
        let entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        entries
            .get(key)
            .filter(|t| t.version == version && t.built_at.elapsed() < TABLE_CACHE_TTL)
            .cloned()
    }

    fn put(&self, key: TableKey, table: Arc<BuiltTable>) {
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if entries.len() >= TABLE_CACHE_ENTRIES && !entries.contains_key(&key) {
            // Full: drop everything stale; if that frees nothing, start over.
            entries.retain(|_, t| t.built_at.elapsed() < TABLE_CACHE_TTL);
            if entries.len() >= TABLE_CACHE_ENTRIES {
                entries.clear();
            }
        }
        // Never replace newer rows with older ones built by a slower request.
        if entries.get(&key).is_none_or(|t| t.version <= table.version) {
            entries.insert(key, table);
        }
    }
}

/// The table for `fq`, from the cache when its office hasn't changed.
async fn built_table(
    svc: &ListingsService,
    cache: &TableCache,
    office: i64,
    fq: &FilterQuery,
) -> Result<Arc<BuiltTable>, WebError> {
    let filter = fq.to_filter();
    let offset = fq.offset();
    let key = filter
        .q
        .is_none()
        .then_some((office, filter.status, offset));
    if let Some(key) = &key {
        let version = svc.office_version(office).await?;
        if let Some(table) = cache.get(key, version) {
            return Ok(table);
        }
    }
    let snap = svc
        .table_snapshot(office, &filter, offset, crate::PAGE_SIZE)
        .await?;
    let shown = offset + i64::try_from(snap.rows.len()).unwrap_or(i64::MAX);
    let total = snap.matching.unwrap_or(shown);
    let rows_html = common::ui::render(&RowsPartial {
        listings: snap.rows,
        total,
        shown,
        more_url: snap.matching.map(|_| fq.next_page_url(shown)),
        first_page: offset == 0,
        filtered: fq.is_filtered(),
        office,
    })
    .map_err(|e| {
        tracing::error!(error = %e);
        WebError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "خطأ في عرض الصفحة".into(),
        )
    })?;
    let table = Arc::new(BuiltTable {
        version: snap.version,
        built_at: Instant::now(),
        rows_html,
        total,
        counts: snap.counts,
    });
    if let Some(key) = key {
        cache.put(key, table.clone());
    }
    Ok(table)
}

#[derive(Deserialize, Default)]
struct NewQuery {
    /// Text from the landing page's "try it" box, put in the paste box.
    #[serde(default)]
    paste: String,
}

async fn new_form(
    Extension(user): Extension<CurrentUser>,
    Query(q): Query<NewQuery>,
) -> Result<Html<String>, WebError> {
    page(&FormPage {
        paste: q.paste.trim().chars().take(PASTE_MAX_CHARS).collect(),
        ..FormPage::new(user, None, String::new(), ListingInput::default(), None)
    })
}

/// The most text the paste box reads at once (one lead message).
pub const PASTE_MAX_CHARS: usize = 4000;

/// The new-row form after its paste box was read: filled from the first row
/// the AI found, with the pasted text kept so it can be fixed and read again.
/// `read` is the rows found, or a message saying why there are none. Nothing
/// is saved; the person checks the form and presses save.
pub fn read_paste_page(
    user: CurrentUser,
    text: String,
    read: Result<Vec<ListingInput>, String>,
) -> Response {
    let (input, paste_note, paste_error) = match read {
        Ok(rows) => {
            let found = rows.len();
            match rows.into_iter().next() {
                None => (
                    ListingInput::default(),
                    None,
                    Some("ما لقينا عرضاً عقارياً في النص. عبّئ الخانات يدوياً أو الصق رسالة أوضح.".to_string()),
                ),
                Some(first) if found > 1 => (
                    first,
                    Some(format!(
                        "وجدنا {found} عروض في الرسالة وعبّأنا أولها هنا. لإضافتها كلها مرة واحدة أرسل الرسالة لبوت واتساب أو تيليجرام."
                    )),
                    None,
                ),
                Some(first) => (
                    first,
                    Some("عبّأنا الخانات من الرسالة. راجعها ثم اضغط حفظ.".to_string()),
                    None,
                ),
            }
        }
        Err(why) => (ListingInput::default(), None, Some(why)),
    };
    let form = FormPage {
        paste: text.trim().chars().take(PASTE_MAX_CHARS).collect(),
        paste_note,
        paste_error,
        ..FormPage::new(user, None, String::new(), input, None)
    };
    match page(&form) {
        Ok(html) => html.into_response(),
        Err(e) => e.into_response(),
    }
}

async fn edit_form(
    State(svc): State<ListingsService>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<String>,
) -> Result<Response, WebError> {
    let Some(id) = row_id(&id) else {
        return Ok(not_found());
    };
    match svc.get(user.office, id).await? {
        Some(l) => {
            let input = l.to_input();
            Ok(page(&FormPage::for_row(user, &l, input, None))?.into_response())
        }
        None => Ok(Redirect::to("/").into_response()),
    }
}

/// The posted form: every column in [`FIELDS`] plus date and status.
#[derive(Deserialize)]
#[serde(transparent)]
struct ListingForm(HashMap<String, String>);

impl From<ListingForm> for ListingInput {
    fn from(ListingForm(mut f): ListingForm) -> Self {
        let mut input = ListingInput::default();
        for (key, _) in FIELDS {
            input.set(key, f.remove(*key).unwrap_or_default());
        }
        input.listed_on = f
            .get("listed_on")
            .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok());
        input.status = f
            .get("status")
            .and_then(|s| Status::parse(s))
            .unwrap_or_default();
        input
    }
}

impl ListingForm {
    /// The new-row form's one-time key, when it carries a sane one.
    fn form_key(&self) -> Option<String> {
        self.0
            .get("form_key")
            .map(|k| k.trim().to_string())
            .filter(|k| {
                (16..=64).contains(&k.len()) && k.chars().all(|c| c.is_ascii_alphanumeric())
            })
    }

    /// The row version the edit form was opened at.
    fn seen(&self) -> Option<i64> {
        self.0.get("seen").and_then(|v| v.trim().parse().ok())
    }
}

async fn create(
    State(svc): State<ListingsService>,
    Extension(user): Extension<CurrentUser>,
    Form(form): Form<ListingForm>,
) -> Result<Response, WebError> {
    let key = form.form_key();
    let input: ListingInput = form.into();
    let saved = match &key {
        Some(k) => svc.create_once(&user, input.clone(), Source::Web, k).await,
        None => svc.create(&user, input.clone(), Source::Web).await,
    };
    match saved {
        Ok(_) => Ok(Redirect::to("/").into_response()),
        Err(ListingsError::Invalid(msg)) => {
            let mut form = FormPage::new(user, None, String::new(), input, Some(msg.into()));
            if let Some(k) = key {
                form.form_key = k;
            }
            Ok((StatusCode::UNPROCESSABLE_ENTITY, page(&form)?).into_response())
        }
        Err(e) => Err(e.into()),
    }
}

async fn update(
    State(svc): State<ListingsService>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<String>,
    Form(form): Form<ListingForm>,
) -> Result<Response, WebError> {
    let Some(id) = row_id(&id) else {
        return Ok(not_found());
    };
    let seen = form.seen();
    let input: ListingInput = form.into();
    match svc.update_seen(&user, id, input.clone(), seen).await {
        Ok(Update::Saved(_)) => Ok(Redirect::to("/").into_response()),
        Ok(Update::Changed(now)) => {
            let saved_now = FIELDS
                .iter()
                .filter(|(k, _)| now.to_input().get(k) != input.get(k).trim())
                .map(|(k, label)| (*label, now.to_input().get(k).to_string()))
                .collect();
            let form = FormPage {
                saved_now,
                ..FormPage::for_row(user, &now, input, Some(
                    "تغيّر هذا العرض بعد أن فتحته (من نافذة أخرى أو بيد شخص آخر)، فلم نحفظ تعديلك فوقه. ما كتبته باقٍ هنا وتحته ما حُفظ في الأثناء: راجعه ثم اضغط حفظ لاعتماد نسختك.".into(),
                ))
            };
            Ok((StatusCode::CONFLICT, page(&form)?).into_response())
        }
        Ok(Update::Gone) => {
            let form = FormPage::new(user, None, String::new(), input, Some(
                "حُذف هذا العرض (من نافذة أخرى أو بيد شخص آخر) قبل أن تحفظ. ما كتبته باقٍ هنا: اضغط حفظ لإضافته عرضاً جديداً، أو إلغاء.".into(),
            ));
            Ok((StatusCode::CONFLICT, page(&form)?).into_response())
        }
        Ok(Update::NotAllowed(row)) => {
            let form = FormPage::for_row(user, &row, row.to_input(), Some(
                "لا يمكنك تعديل هذا العرض: أضافه شخص آخر، ويعدّله هو أو مالك المكتب. لم يُحفظ شيء.".into(),
            ));
            Ok((StatusCode::FORBIDDEN, page(&form)?).into_response())
        }
        Err(ListingsError::Invalid(msg)) => match svc.get(user.office, id).await? {
            Some(l) => {
                let mut form = FormPage::for_row(user, &l, input, Some(msg.into()));
                // Still the version this form was opened at: a newer save is still caught.
                form.seen = seen;
                Ok((StatusCode::UNPROCESSABLE_ENTITY, page(&form)?).into_response())
            }
            None => Ok(Redirect::to("/").into_response()),
        },
        Err(e) => Err(e.into()),
    }
}

async fn delete(
    State(svc): State<ListingsService>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<String>,
) -> Result<Response, WebError> {
    let Some(id) = row_id(&id) else {
        return Ok(not_found());
    };
    // Deleting a row that is already gone (a second press, another tab) is fine.
    svc.delete(&user, id).await?;
    Ok(Redirect::to("/").into_response())
}

/// CSV with a UTF-8 BOM so Excel opens the Arabic text correctly.
async fn export_csv(
    State(svc): State<ListingsService>,
    Extension(user): Extension<CurrentUser>,
    Query(fq): Query<FilterQuery>,
) -> Result<Response, WebError> {
    // The export holds every matching row, never just the table's first page.
    let listings = svc.list_all(user.office, &fq.to_filter()).await?;
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"aqrgo-listings.csv\"",
            ),
        ],
        to_csv(&listings),
    )
        .into_response())
}

fn csv_cell(s: &str) -> String {
    // Neutralise spreadsheet formulas and quote everything.
    // Tab and CR count too: some importers trim them and then run the formula.
    let s = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{s}")
    } else {
        s.to_string()
    };
    format!("\"{}\"", s.replace('"', "\"\""))
}

pub(crate) fn to_csv(listings: &[Listing]) -> String {
    let mut out = String::from("\u{FEFF}");
    let mut header = vec!["م"];
    header.extend(FIELDS.iter().map(|(_, label)| *label));
    header.extend(["اليوم والتاريخ", "الحالة"]);
    out.push_str(
        &header
            .iter()
            .map(|h| csv_cell(h))
            .collect::<Vec<_>>()
            .join(","),
    );
    out.push_str("\r\n");
    for l in listings {
        let input = l.to_input();
        let mut row = vec![l.ref_no.to_string()];
        row.extend(FIELDS.iter().map(|(k, _)| input.get(k).to_string()));
        row.push(l.date_label());
        row.push(l.status().label_ar().to_string());
        out.push_str(
            &row.iter()
                .map(|c| csv_cell(c))
                .collect::<Vec<_>>()
                .join(","),
        );
        out.push_str("\r\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_has_bom_header_and_escapes() {
        let l = Listing {
            id: 1,
            ref_no: 3,
            offer_type: "أرض للبيع".into(),
            plan_no: "=cmd".into(),
            plot_no: "12".into(),
            area: "\t=HYPERLINK(1)".into(),
            frontages: "شمالية \"30م\"".into(),
            location: "".into(),
            price: "".into(),
            buyer: "".into(),
            seller: "".into(),
            broker: "".into(),
            rooms: "44".into(),
            bathrooms: "".into(),
            floors: "".into(),
            units: "".into(),
            income: "".into(),
            details: "مصعد".into(),
            listed_on: NaiveDate::from_ymd_opt(2026, 11, 13).unwrap(),
            status: "sold".into(),
            source: "web".into(),
            added_by: 1,
            added_by_name: String::new(),
            version: 0,
        };
        let csv = to_csv(&[l]);
        assert!(csv.starts_with("\u{FEFF}\"م\",\"نوع العرض\""));
        assert!(csv.contains("\"'=cmd\""));
        assert!(csv.contains("\"'\t=HYPERLINK(1)\""));
        assert!(csv.contains("\"شمالية \"\"30م\"\"\""));
        assert!(csv.contains("\"مباع\""));
        assert!(csv.contains("\"عدد الغرف\"") && csv.contains("\"مصعد\""));
    }
}

#[cfg(test)]
mod form_tests {
    use super::*;

    #[test]
    fn form_sections_hold_every_field_once() {
        let mut keys: Vec<&str> = form_sections()
            .into_iter()
            .flat_map(|(_, fields)| fields.into_iter().map(|(k, _)| k))
            .collect();
        keys.sort_unstable();
        let mut all: Vec<&str> = FIELDS.iter().map(|(k, _)| *k).collect();
        all.sort_unstable();
        assert_eq!(keys, all);
    }
}
