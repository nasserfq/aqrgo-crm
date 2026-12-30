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

use crate::{
    model::{slug_in_host, MAX_LOGO_BYTES},
    Logo, PublicListing, PublicSite, Site, SiteInput, SitesError, SitesService, DEFAULT_ACCENT,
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
    match req.uri().path() {
        "/" => render_site(&s, &slug).await,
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
}

impl SitePage {
    fn initials(&self) -> String {
        self.site.company_name.chars().take(1).collect()
    }

    fn wa_listing_url(&self, base_wa: &str, p: &PublicListing) -> String {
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
        Ok(Some(PublicSite { site, listings })) => html(&SitePage {
            site,
            listings,
            sample: None,
        }),
        Ok(None) => not_found(),
        Err(e) => server_error(e),
    }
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
