//! Pages for the sites module: the owner's settings form (behind sign-in),
//! and the public site at `/s/<slug>` and at `<slug>.<base domain>`.

use std::collections::{BTreeSet, HashSet};

use askama::Template;
use axum::{
    body::Body,
    extract::{DefaultBodyLimit, Multipart, Path, Query, Request, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    middleware::Next,
    response::{Html, IntoResponse, Redirect, Response},
    routing::get,
    Extension, Form, Router,
};
use common::{ui::Nav, CurrentUser};
use serde::Deserialize;

use chrono::{DateTime, Utc};
use serde_json::{json, Value};

use crate::{
    model::{slug_in_host, MAX_LOGO_BYTES},
    Indexing, Logo, PublicListing, PublicSite, Site, SiteInput, SitesError, SitesService,
    DEFAULT_ACCENT,
};

#[derive(Clone, Debug)]
pub struct SitesWeb {
    service: SitesService,
    /// Sites live one level under this domain, e.g. `aqrgo.com`.
    base_domain: String,
    /// `https://` in production; links to a site are `{scheme}{slug}.{host}`.
    scheme: String,
    /// The CRM's host with any port, without `www.` (e.g. `aqrgo.com`).
    host: String,
}

impl SitesWeb {
    /// The owner's site settings, if they made one (for their data export).
    pub async fn own_site(&self, owner: i64) -> Result<Option<Site>, SitesError> {
        self.service.get(owner).await
    }

    /// See [`SitesService::forget_owner`].
    pub async fn forget_owner(&self, owner: i64) -> Result<(), sqlx::Error> {
        self.service.forget_owner(owner).await
    }

    /// `public_url` is the CRM's own address, e.g. `https://aqrgo.com`.
    pub fn new(service: SitesService, public_url: &str) -> Self {
        let (scheme, rest) = public_url
            .split_once("://")
            .unwrap_or(("https", public_url));
        let host = rest.split('/').next().unwrap_or("").to_lowercase();
        let host = host.strip_prefix("www.").unwrap_or(&host).to_string();
        Self {
            service,
            base_domain: host.split(':').next().unwrap_or("").to_string(),
            scheme: format!("{scheme}://"),
            host,
        }
    }

    /// A site's one public address, e.g. `https://alnukhba.aqrgo.com`.
    pub fn site_url(&self, slug: &str) -> String {
        format!("{}{}.{}", self.scheme, slug, self.host)
    }

    /// Whether `host` is the CRM's own address (or a local test/healthcheck host)
    /// rather than an unknown/foreign host arriving via the catch-all proxy.
    fn is_crm_host(&self, host: &str) -> bool {
        let host = host.trim().to_ascii_lowercase();
        let host = host.split(':').next().unwrap_or("");
        host.is_empty()
            || host == self.base_domain
            || host == format!("www.{}", self.base_domain)
            || host == "localhost"
            || host == "127.0.0.1"
    }
}

/// The office's website belongs to its owner; agents go to the team page,
/// which says who runs it.
async fn owners_only(req: Request, next: Next) -> Response {
    match req.extensions().get::<CurrentUser>() {
        Some(u) if u.is_owner() => next.run(req).await,
        _ => Redirect::to("/team").into_response(),
    }
}

/// The office owner's settings page. Needs `common::CurrentUser` in extensions.
pub fn settings_router(state: SitesWeb) -> Router {
    Router::new()
        .route("/site", get(settings_page).post(save))
        .route(
            "/site/logo",
            get(own_logo)
                .post(upload_logo)
                .layer(DefaultBodyLimit::max(MAX_LOGO_BYTES + 64 * 1024)),
        )
        .route_layer(axum::middleware::from_fn(owners_only))
        .with_state(state)
}

/// On the CRM's own address: old `/s/<slug>` links move to the site's own
/// address, plus the certificate check the proxy calls before it asks
/// Let's Encrypt for `<slug>.<base domain>`.
pub fn public_router(state: SitesWeb) -> Router {
    Router::new()
        .route("/sample-site", get(sample_site))
        .route("/s/{slug}", get(to_site_address))
        .route("/sites/tls-check", get(tls_check))
        .with_state(state)
}

/// Middleware for the whole app: a request for `<slug>.<base domain>` is
/// answered here with that site, and never reaches the CRM's own pages.
pub async fn subdomain(State(s): State<SitesWeb>, req: Request, next: Next) -> Response {
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    let Some(slug) = slug_in_host(host, &s.base_domain) else {
        if s.is_crm_host(host) || req.uri().path() == "/healthz" {
            return next.run(req).await;
        }
        return not_found();
    };
    let path = req.uri().path().to_string();
    if let Some(n) = path.strip_prefix("/listing/") {
        return match n.parse::<i32>() {
            Ok(ref_no) if ref_no > 0 => render_listing(&s, &slug, ref_no).await,
            _ => not_found(),
        };
    }
    match path.as_str() {
        "/" => render_site(&s, &slug).await,
        "/robots.txt" => site_robots(&s, &slug).await,
        "/sitemap.xml" => site_sitemap(&s, &slug).await,
        "/logo" => serve_logo(&s, &slug).await,
        // Browsers ask every site for its icon. Without a logo there is no
        // icon; a 404 would log an error in each visitor's console.
        "/favicon.ico" => match serve_logo(&s, &slug).await {
            res if res.status() == StatusCode::NOT_FOUND => StatusCode::NO_CONTENT.into_response(),
            res => res,
        },
        _ => not_found(),
    }
}

// ---------- public site ----------

#[derive(Template)]
#[template(path = "site.html")]
struct SitePage {
    site: Site,
    listings: Vec<PublicListing>,
    /// On the made-up sample site: where its "start free" link goes.
    sample: Option<&'static str>,
    /// The site's own address without a trailing slash ("" on the sample).
    base_url: String,
    /// Structured data for search engines and AI assistants ("" on the sample).
    json_ld: String,
}

impl SitePage {
    fn initials(&self) -> String {
        self.site.company_name.chars().take(1).collect()
    }

    fn wa_listing_url(&self, base_wa: &str, p: &PublicListing) -> String {
        wa_listing_url(base_wa, p)
    }
}

/// A WhatsApp link that opens with a question about listing `p`.
fn wa_listing_url(base_wa: &str, p: &PublicListing) -> String {
    let mut parts = Vec::new();
    if !p.offer_type.is_empty() {
        parts.push(p.offer_type.as_str());
    }
    if !p.location.is_empty() {
        parts.push(p.location.as_str());
    }
    if !p.price.is_empty() {
        parts.push(p.price.as_str());
    }
    if parts.is_empty() {
        return base_wa.to_string();
    }
    let msg = format!("السلام عليكم، أستفسر عن العرض: {}", parts.join(" - "));
    let encoded: String = msg
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect();
    format!("{base_wa}?text={encoded}")
}

#[derive(Template)]
#[template(path = "listing.html")]
struct ListingPage {
    site: Site,
    listing: PublicListing,
    /// Other offers of the same office whose pages search engines may index.
    others: Vec<PublicListing>,
    base_url: String,
    json_ld: String,
    indexing: Indexing,
}

impl ListingPage {
    fn initials(&self) -> String {
        self.site.company_name.chars().take(1).collect()
    }

    fn indexed(&self) -> bool {
        self.indexing == Indexing::Index
    }

    fn wa_url(&self, base_wa: &str) -> String {
        wa_listing_url(base_wa, &self.listing)
    }

    fn listed_label(&self) -> String {
        common::dates::full_ar_display(self.listing.listed_on)
    }

    /// The day of the last save, when it differs from the day it was added.
    fn saved_label(&self) -> Option<String> {
        // Riyadh is UTC+3 all year.
        let saved = (self.listing.saved_at()? + chrono::TimeDelta::hours(3)).date_naive();
        (saved != self.listing.listed_on).then(|| common::dates::full_ar_display(saved))
    }
}

/// `/sample-site`: what an office's public site looks like, with a made-up
/// office and made-up listings, so visitors can see one before signing up.
/// No phone, WhatsApp or e-mail, so nobody real gets contacted.
async fn sample_site() -> Response {
    let site = Site {
        owner_id: 0,
        slug: "sample".to_string(),
        published: true,
        company_name: "مكتب النخبة العقاري (تجريبي)".to_string(),
        tagline: "عروض مختارة في شمال الرياض".to_string(),
        about: "مكتب تجريبي يوضح شكل موقعك على AQRGO. كل الأسماء والعروض هنا من خيالنا.".to_string(),
        services: "بيع وشراء الأراضي والفلل\nتأجير الشقق والمحلات\nتقييم العقار قبل البيع"
            .to_string(),
        license_no: String::new(),
        phone: String::new(),
        whatsapp: String::new(),
        email: String::new(),
        address: "الرياض".to_string(),
        map_url: String::new(),
        accent: "#6c4fd8".to_string(),
        has_logo: false,
    };
    let listing =
        |offer_type: &str, location: &str, area: &str, price: &str, rooms: &str| PublicListing {
            ref_no: 0,
            listed_on: common::dates::today_riyadh(),
            saved_at_micros: 0,
            offer_type: offer_type.to_string(),
            location: location.to_string(),
            area: area.to_string(),
            price: price.to_string(),
            rooms: rooms.to_string(),
            bathrooms: String::new(),
            floors: String::new(),
            frontages: String::new(),
        };
    let listings = vec![
        listing("أرض للبيع", "حي الملقا", "625 م²", "2,450,000 ريال", ""),
        listing("فيلا للبيع", "حي النرجس", "360 م²", "1,900,000 ريال", "5"),
        listing(
            "شقة للإيجار",
            "حي الياسمين",
            "180 م²",
            "55,000 ريال سنوياً",
            "3",
        ),
        listing("عمارة للبيع", "حي الخليج", "900 م²", "6,800,000 ريال", ""),
    ];
    html(&SitePage {
        site,
        listings,
        sample: Some("/login"),
        base_url: String::new(),
        json_ld: String::new(),
    })
}

async fn to_site_address(State(s): State<SitesWeb>, Path(slug): Path<String>) -> Response {
    let host = format!("{slug}.{}", s.base_domain);
    match s.service.slug_for_host(&host, &s.base_domain).await {
        Ok(Some(slug)) => Redirect::permanent(&format!("{}/", s.site_url(&slug))).into_response(),
        Ok(None) => not_found(),
        Err(e) => server_error(e),
    }
}

async fn render_site(s: &SitesWeb, slug: &str) -> Response {
    match s.service.public(slug).await {
        Ok(Some(PublicSite { site, listings })) => {
            let base_url = s.site_url(&site.slug);
            let json_ld = script_json(&site_json_ld(&site, &listings, &base_url, Utc::now()));
            html(&SitePage {
                site,
                listings,
                sample: None,
                base_url,
                json_ld,
            })
        }
        Ok(None) => not_found(),
        Err(e) => server_error(e),
    }
}

/// `/listing/<ref_no>`: one offer on its own page, rendered on the server.
/// Every page is open to people; only those that pass the quality gate
/// ([`PublicListing::indexing`]) are open to search engines.
async fn render_listing(s: &SitesWeb, slug: &str, ref_no: i32) -> Response {
    let Some(PublicSite { site, listings }) = (match s.service.public(slug).await {
        Ok(found) => found,
        Err(e) => return server_error(e),
    }) else {
        return not_found();
    };
    let now = Utc::now();
    let Some(listing) = listings.iter().find(|l| l.ref_no == ref_no).cloned() else {
        return not_found();
    };
    let indexing = listing.indexing(&site, now);
    let others: Vec<PublicListing> = listings
        .into_iter()
        .filter(|l| l.ref_no != ref_no && l.indexing(&site, now) == Indexing::Index)
        .take(6)
        .collect();
    let base_url = s.site_url(&site.slug);
    let json_ld = script_json(&listing_json_ld(&site, &listing, &base_url));
    let mut res = html(&ListingPage {
        site,
        listing,
        others,
        base_url,
        json_ld,
        indexing,
    });
    if indexing == Indexing::NoIndex {
        res.headers_mut().insert(
            header::HeaderName::from_static("x-robots-tag"),
            HeaderValue::from_static("noindex, follow"),
        );
    }
    res
}

/// Agents' sites let every crawler in, search and AI alike. Pages that fail
/// the quality gate stay crawlable on purpose: a crawler has to fetch a page
/// to read its `noindex`.
async fn site_robots(s: &SitesWeb, slug: &str) -> Response {
    match s.service.public(slug).await {
        Ok(Some(PublicSite { site, .. })) => {
            let body = format!(
                "User-agent: *\nAllow: /\n\nSitemap: {}/sitemap.xml\n",
                s.site_url(&site.slug)
            );
            text_response("text/plain; charset=utf-8", body)
        }
        Ok(None) => not_found(),
        Err(e) => server_error(e),
    }
}

/// The home page and every listing page that passes the quality gate.
async fn site_sitemap(s: &SitesWeb, slug: &str) -> Response {
    match s.service.public(slug).await {
        Ok(Some(PublicSite { site, listings })) => {
            let base = s.site_url(&site.slug);
            text_response(
                "application/xml; charset=utf-8",
                sitemap_xml(&site, &listings, &base, Utc::now()),
            )
        }
        Ok(None) => not_found(),
        Err(e) => server_error(e),
    }
}

fn text_response(content_type: &'static str, body: String) -> Response {
    (
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, "public, max-age=3600"),
        ],
        body,
    )
        .into_response()
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn sitemap_xml(site: &Site, listings: &[PublicListing], base: &str, now: DateTime<Utc>) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n",
    );
    out.push_str(&format!("  <url><loc>{}/</loc></url>\n", xml_escape(base)));
    for l in listings
        .iter()
        .filter(|l| l.indexing(site, now) == Indexing::Index)
    {
        let lastmod = l
            .saved_at()
            .map(|d| format!("<lastmod>{}</lastmod>", d.format("%Y-%m-%d")))
            .unwrap_or_default();
        out.push_str(&format!(
            "  <url><loc>{}{}</loc>{lastmod}</url>\n",
            xml_escape(base),
            l.path()
        ));
    }
    out.push_str("</urlset>\n");
    out
}

/// JSON that is safe inside `<script>`: no `</script>` can end it early.
fn script_json(v: &Value) -> String {
    v.to_string()
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
}

fn agent_json(site: &Site, base: &str) -> Value {
    let mut org = json!({
        "@type": "RealEstateAgent",
        "@id": format!("{base}/#agent"),
        "name": site.company_name,
        "url": format!("{base}/"),
    });
    if !site.address.is_empty() {
        org["address"] = json!(site.address);
    }
    if let Some(tel) = site.phone_link() {
        org["telephone"] = json!(tel.trim_start_matches("tel:"));
    }
    if site.has_logo {
        org["logo"] = json!(format!("{base}/logo"));
    }
    if !site.license_no.is_empty() {
        org["identifier"] = json!({
            "@type": "PropertyValue",
            "name": "رخصة فال",
            "value": site.license_no,
        });
    }
    org
}

/// The office and an `ItemList` of the listing pages that pass the gate,
/// built from the same rows as the cards on the page.
fn site_json_ld(site: &Site, listings: &[PublicListing], base: &str, now: DateTime<Utc>) -> Value {
    let items: Vec<Value> = listings
        .iter()
        .filter(|l| l.indexing(site, now) == Indexing::Index)
        .enumerate()
        .map(|(i, l)| {
            json!({
                "@type": "ListItem",
                "position": i + 1,
                "url": format!("{base}{}", l.path()),
                "name": l.title(),
            })
        })
        .collect();
    let mut graph = vec![agent_json(site, base)];
    if !items.is_empty() {
        graph.push(json!({
            "@type": "ItemList",
            "name": format!("العقارات المتاحة لدى {}", site.company_name),
            "numberOfItems": items.len(),
            "itemListElement": items,
        }));
    }
    json!({ "@context": "https://schema.org", "@graph": graph })
}

fn listing_json_ld(site: &Site, l: &PublicListing, base: &str) -> Value {
    let url = format!("{base}{}", l.path());
    let mut listing = json!({
        "@type": "RealEstateListing",
        "@id": url,
        "url": url,
        "name": l.title(),
        "description": l.summary(&site.company_name),
        "datePosted": l.listed_on.format("%Y-%m-%d").to_string(),
        "provider": { "@id": format!("{base}/#agent") },
    });
    if let Some(saved) = l.saved_at() {
        listing["dateModified"] = json!(saved.format("%Y-%m-%d").to_string());
    }
    json!({
        "@context": "https://schema.org",
        "@graph": [
            agent_json(site, base),
            listing,
            {
                "@type": "BreadcrumbList",
                "itemListElement": [
                    { "@type": "ListItem", "position": 1, "name": site.company_name, "item": format!("{base}/") },
                    { "@type": "ListItem", "position": 2, "name": "العقارات المتاحة", "item": format!("{base}/#properties") },
                    { "@type": "ListItem", "position": 3, "name": l.title(), "item": url },
                ],
            },
        ],
    })
}

async fn serve_logo(s: &SitesWeb, slug: &str) -> Response {
    match s.service.logo(slug).await {
        Ok(Some(logo)) => logo_response(logo),
        Ok(None) => not_found(),
        Err(e) => server_error(e),
    }
}

#[derive(Deserialize)]
struct TlsQuery {
    host: Option<String>,
}

async fn tls_check(State(s): State<SitesWeb>, Query(q): Query<TlsQuery>) -> Response {
    let host = q.host.unwrap_or_default();
    match s.service.slug_for_host(&host, &s.base_domain).await {
        Ok(Some(_)) => StatusCode::OK.into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(e) => server_error(e),
    }
}

// ---------- settings ----------

/// One available listing on the form, with whether the site shows it.
struct ListingChoice {
    id: i64,
    offer_type: String,
    location: String,
    price: String,
    shown: bool,
}

#[derive(Template)]
#[template(path = "settings.html")]
struct SettingsPage {
    user: CurrentUser,
    nav: Nav,
    input: SiteInput,
    exists: bool,
    is_published: bool,
    has_logo: bool,
    choices: Vec<ListingChoice>,
    site_url: String,
    base_domain: String,
    saved: bool,
    error: Option<String>,
}

#[derive(Deserialize, Default)]
struct SettingsQuery {
    saved: Option<String>,
}

/// What the settings page says above the form.
enum Banner {
    None,
    Saved,
    Error(String),
}

impl SettingsPage {
    async fn build(
        s: &SitesWeb,
        user: CurrentUser,
        input: SiteInput,
        site: Option<&Site>,
        banner: Banner,
    ) -> Result<Self, SitesError> {
        let (saved, error) = match banner {
            Banner::None => (false, None),
            Banner::Saved => (true, None),
            Banner::Error(msg) => (false, Some(msg)),
        };
        let hidden: HashSet<i64> = input.hidden_listings.iter().copied().collect();
        let choices = s
            .service
            .available_listings(user.office)
            .await?
            .into_iter()
            .map(|l| ListingChoice {
                id: l.id,
                offer_type: l.offer_type,
                location: l.location,
                price: l.price,
                shown: !hidden.contains(&l.id),
            })
            .collect();
        let slug = site.map(|x| x.slug.clone()).unwrap_or_default();
        Ok(Self {
            nav: Nav::Site,
            site_url: s.site_url(&slug),
            base_domain: s.base_domain.clone(),
            exists: site.is_some(),
            is_published: site.is_some_and(|x| x.published),
            has_logo: site.is_some_and(|x| x.has_logo),
            user,
            input,
            choices,
            saved,
            error,
        })
    }
}

async fn settings_page(
    State(s): State<SitesWeb>,
    Extension(user): Extension<CurrentUser>,
    Query(q): Query<SettingsQuery>,
) -> Response {
    let result = async {
        let site = s.service.get(user.office).await?;
        let input = match &site {
            Some(site) => site.to_input(s.service.hidden_listings(user.office).await?),
            None => SiteInput {
                company_name: user.name.clone(),
                accent: DEFAULT_ACCENT.into(),
                ..Default::default()
            },
        };
        SettingsPage::build(
            &s,
            user,
            input,
            site.as_ref(),
            if q.saved.is_some() {
                Banner::Saved
            } else {
                Banner::None
            },
        )
        .await
    }
    .await;
    match result {
        Ok(page) => html(&page),
        Err(e) => server_error(e),
    }
}

/// The posted form, as pairs: listing checkboxes repeat the same key.
#[derive(Deserialize)]
#[serde(transparent)]
struct SettingsForm(Vec<(String, String)>);

impl SettingsForm {
    fn value(&self, key: &str) -> String {
        self.0
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    }

    fn ids(&self, key: &str) -> BTreeSet<i64> {
        self.0
            .iter()
            .filter(|(k, _)| k == key)
            .filter_map(|(_, v)| v.parse().ok())
            .collect()
    }

    /// Listings on the form that were left unticked are hidden. Hidden
    /// listings that were not on the form (reserved or sold now) stay hidden.
    fn into_input(self, previously_hidden: Vec<i64>) -> SiteInput {
        let listed = self.ids("listed");
        let shown = self.ids("show");
        let mut hidden: BTreeSet<i64> = previously_hidden
            .into_iter()
            .filter(|id| !listed.contains(id))
            .collect();
        hidden.extend(listed.difference(&shown));
        SiteInput {
            slug: self.value("slug"),
            published: self.value("published") == "on",
            company_name: self.value("company_name"),
            tagline: self.value("tagline"),
            about: self.value("about"),
            services: self.value("services"),
            license_no: self.value("license_no"),
            phone: self.value("phone"),
            whatsapp: self.value("whatsapp"),
            email: self.value("email"),
            address: self.value("address"),
            map_url: self.value("map_url"),
            accent: self.value("accent"),
            hidden_listings: hidden.into_iter().collect(),
        }
    }
}

async fn save(
    State(s): State<SitesWeb>,
    Extension(user): Extension<CurrentUser>,
    Form(form): Form<SettingsForm>,
) -> Response {
    let previously_hidden = match s.service.hidden_listings(user.office).await {
        Ok(h) => h,
        Err(e) => return server_error(e),
    };
    let input = form.into_input(previously_hidden);
    match s.service.save(user.office, input.clone()).await {
        Ok(_) => Redirect::to("/site?saved=1").into_response(),
        Err(SitesError::Invalid(msg)) => invalid(&s, user, Some(input), msg).await,
        Err(e) => server_error(e),
    }
}

const LOGO_TOO_BIG: &str = "الشعار أكبر من ٥١٢ كيلوبايت";

async fn upload_logo(
    State(s): State<SitesWeb>,
    Extension(user): Extension<CurrentUser>,
    mut multipart: Multipart,
) -> Response {
    let mut upload = Err(SitesError::Invalid("اختر صورة الشعار أولاً"));
    loop {
        match multipart.next_field().await {
            Ok(Some(field)) if field.name() == Some("logo") => {
                // Reading fails when the body is over the route's size limit.
                match field.bytes().await {
                    Ok(b) if !b.is_empty() => upload = Ok(b.to_vec()),
                    Ok(_) => {}
                    Err(_) => upload = Err(SitesError::Invalid(LOGO_TOO_BIG)),
                }
                break;
            }
            Ok(Some(_)) => {}
            Ok(None) => break,
            Err(_) => {
                upload = Err(SitesError::Invalid(LOGO_TOO_BIG));
                break;
            }
        }
    }
    let result = match upload {
        Ok(bytes) => s.service.set_logo(user.office, bytes).await,
        Err(e) => Err(e),
    };
    match result {
        Ok(()) => Redirect::to("/site?saved=1").into_response(),
        Err(SitesError::Invalid(msg)) => invalid(&s, user, None, msg).await,
        Err(e) => server_error(e),
    }
}

/// The owner's logo for the settings preview, even before publishing.
async fn own_logo(State(s): State<SitesWeb>, Extension(user): Extension<CurrentUser>) -> Response {
    match s.service.own_logo(user.office).await {
        Ok(Some(logo)) => private_logo_response(logo),
        Ok(None) => not_found(),
        Err(e) => server_error(e),
    }
}

/// The settings form again with an error. `input` is what was posted, or
/// `None` to show what is saved.
async fn invalid(
    s: &SitesWeb,
    user: CurrentUser,
    input: Option<SiteInput>,
    msg: &'static str,
) -> Response {
    let page = async {
        let site = s.service.get(user.office).await?;
        let input = match (input, &site) {
            (Some(i), _) => i,
            (None, Some(x)) => x.to_input(s.service.hidden_listings(user.office).await?),
            (None, None) => SiteInput::default(),
        };
        SettingsPage::build(s, user, input, site.as_ref(), Banner::Error(msg.into())).await
    }
    .await;
    match page {
        Ok(page) => (StatusCode::UNPROCESSABLE_ENTITY, html(&page)).into_response(),
        Err(e) => server_error(e),
    }
}

// ---------- helpers ----------

fn logo_response(Logo(bytes, content_type): Logo) -> Response {
    logo_response_with_cache(bytes, content_type, "public, max-age=300")
}

fn private_logo_response(Logo(bytes, content_type): Logo) -> Response {
    logo_response_with_cache(bytes, content_type, "private, no-store")
}

fn logo_response_with_cache(
    bytes: Vec<u8>,
    content_type: String,
    cache_control: &'static str,
) -> Response {
    (
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, cache_control.to_string()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        ],
        bytes,
    )
        .into_response()
}

fn html<T: Template>(t: &T) -> Response {
    match common::ui::render(t) {
        Ok(body) => Html(body).into_response(),
        Err(e) => {
            tracing::error!(error = %e);
            (StatusCode::INTERNAL_SERVER_ERROR, "خطأ في عرض الصفحة").into_response()
        }
    }
}

fn not_found() -> Response {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    (
        StatusCode::NOT_FOUND,
        headers,
        Body::from("<!doctype html><html dir=rtl lang=ar><meta charset=utf-8><meta name=viewport content='width=device-width,initial-scale=1'><body style='font-family:sans-serif;padding:3rem;text-align:center'><h1>الصفحة غير موجودة</h1><p>لا يوجد موقع منشور بهذا العنوان.</p></body></html>"),
    )
        .into_response()
}

fn server_error(e: SitesError) -> Response {
    tracing::error!(error = %e, "sites error");
    (StatusCode::INTERNAL_SERVER_ERROR, "حدث خطأ، حاول مرة أخرى").into_response()
}
