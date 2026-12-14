//! Server-rendered pages for the listings table. Expects `auth` middleware
//! to have put a `common::CurrentUser` into the request extensions.

use std::collections::HashMap;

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
    Filter, Listing, ListingInput, ListingsError, ListingsService, Source, Status, FIELDS,
    OFFER_TYPE_SUGGESTIONS,
};

pub fn router(service: ListingsService) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/rows", get(rows))
        .route("/export.csv", get(export_csv))
        .route("/listings/new", get(new_form).post(create))
        .route("/listings/{id}", get(edit_form).post(update))
        .route("/listings/{id}/delete", post(delete))
        .with_state(service)
}

#[derive(Deserialize, Default)]
struct FilterQuery {
    q: Option<String>,
    status: Option<String>,
    /// Rows already drawn, when the table asks for the next page.
    offset: Option<i64>,
}

impl FilterQuery {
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
struct IndexPage {
    user: CurrentUser,
    nav: Nav,
    listings: Vec<Listing>,
    /// Rows matching the search; more than `listings.len()` when capped.
    total: i64,
    /// Rows drawn so far, this page included.
    shown: i64,
    /// The next page's address, while rows are left to draw.
    more_url: Option<String>,
    /// Whether this is the table's first page (the only one that can be empty).
    first_page: bool,
    q: String,
    status: String,
    statuses: [Status; 3],
    fields: &'static [(&'static str, &'static str)],
    filtered: bool,
    counts: crate::StatusCounts,
    /// Rows added by someone other than the office owner show who added them.
    office: i64,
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
            ..Self::new(user, Some(l.id), l.number(), input, error)
        }
    }

    /// The form's fields in titled groups, so a long form reads in steps.
    fn sections(&self) -> Vec<(&'static str, Vec<(&'static str, &'static str)>)> {
        form_sections()
    }

    fn is_multiline(&self, key: &str) -> bool {
        matches!(
            key,
            "frontages" | "buyer" | "seller" | "broker" | "income" | "details"
        )
    }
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
    Extension(user): Extension<CurrentUser>,
    Query(fq): Query<FilterQuery>,
) -> Result<Html<String>, WebError> {
    let t = table_page(&svc, user.office, &fq).await?;
    let counts = svc.status_counts(user.office).await?;
    let office = user.office;
    page(&IndexPage {
        user,
        nav: Nav::Listings,
        listings: t.listings,
        total: t.total,
        shown: t.shown,
        more_url: t.more_url,
        first_page: t.first_page,
        q: fq.q.clone().unwrap_or_default(),
        status: fq.status.clone().unwrap_or_default(),
        statuses: Status::ALL,
        fields: FIELDS,
        filtered: fq.is_filtered(),
        counts,
        office,
    })
}

async fn rows(
    State(svc): State<ListingsService>,
    Extension(user): Extension<CurrentUser>,
    Query(fq): Query<FilterQuery>,
) -> Result<Html<String>, WebError> {
    let t = table_page(&svc, user.office, &fq).await?;
    page(&RowsPartial {
        listings: t.listings,
        total: t.total,
        shown: t.shown,
        more_url: t.more_url,
        first_page: t.first_page,
        filtered: fq.is_filtered(),
        office: user.office,
    })
}

/// One page of the table, and what the page needs to offer the next one.
struct TablePage {
    listings: Vec<Listing>,
    /// Rows matching the search, in all.
    total: i64,
    /// Rows drawn once this page is in.
    shown: i64,
    more_url: Option<String>,
    first_page: bool,
}

/// The rows after `fq.offset`, [`crate::PAGE_SIZE`] at most. Matching rows
/// are counted only when some are left over.
async fn table_page(
    svc: &ListingsService,
    owner: i64,
    fq: &FilterQuery,
) -> Result<TablePage, WebError> {
    let filter = fq.to_filter();
    let offset = fq.offset.unwrap_or(0).max(0);
    // One row past the page says whether there is a next one.
    let mut listings = svc
        .page(owner, &filter, offset, crate::PAGE_SIZE + 1)
        .await?;
    let more = i64::try_from(listings.len()).unwrap_or(i64::MAX) > crate::PAGE_SIZE;
    listings.truncate(usize::try_from(crate::PAGE_SIZE).unwrap_or(usize::MAX));
    let shown = offset + i64::try_from(listings.len()).unwrap_or(i64::MAX);
    let total = if more {
        svc.count(owner, &filter).await?
    } else {
        shown
    };
    Ok(TablePage {
        listings,
        total,
        shown,
        more_url: more.then(|| fq.next_page_url(shown)),
        first_page: offset == 0,
    })
}

async fn new_form(Extension(user): Extension<CurrentUser>) -> Result<Html<String>, WebError> {
    page(&FormPage::new(
        user,
        None,
        String::new(),
        ListingInput::default(),
        None,
    ))
}

async fn edit_form(
    State(svc): State<ListingsService>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<i64>,
) -> Result<Response, WebError> {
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

async fn create(
    State(svc): State<ListingsService>,
    Extension(user): Extension<CurrentUser>,
    Form(form): Form<ListingForm>,
) -> Result<Response, WebError> {
    let input: ListingInput = form.into();
    match svc.create(&user, input.clone(), Source::Web).await {
        Ok(_) => Ok(Redirect::to("/").into_response()),
        Err(ListingsError::Invalid(msg)) => Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            page(&FormPage::new(
                user,
                None,
                String::new(),
                input,
                Some(msg.into()),
            ))?,
        )
            .into_response()),
        Err(e) => Err(e.into()),
    }
}

async fn update(
    State(svc): State<ListingsService>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<i64>,
    Form(form): Form<ListingForm>,
) -> Result<Response, WebError> {
    let input: ListingInput = form.into();
    match svc.update(&user, id, input.clone()).await {
        Ok(_) => Ok(Redirect::to("/").into_response()),
        Err(ListingsError::Invalid(msg)) => match svc.get(user.office, id).await? {
            Some(l) => Ok((
                StatusCode::UNPROCESSABLE_ENTITY,
                page(&FormPage::for_row(user, &l, input, Some(msg.into())))?,
            )
                .into_response()),
            None => Ok(Redirect::to("/").into_response()),
        },
        Err(e) => Err(e.into()),
    }
}

async fn delete(
    State(svc): State<ListingsService>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<i64>,
) -> Result<Redirect, WebError> {
    svc.delete(&user, id).await?;
    Ok(Redirect::to("/"))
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
    let s = if s.starts_with(['=', '+', '-', '@']) {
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
            area: "625".into(),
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
        };
        let csv = to_csv(&[l]);
        assert!(csv.starts_with("\u{FEFF}\"م\",\"نوع العرض\""));
        assert!(csv.contains("\"'=cmd\""));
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
