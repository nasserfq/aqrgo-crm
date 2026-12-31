use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
use serde::{Deserialize, Serialize};

/// The brand lavender, used until the owner picks their own colour.
pub const DEFAULT_ACCENT: &str = "#6c4fd8";

/// Everything the owner fills in on the site form.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteInput {
    pub slug: String,
    pub published: bool,
    pub company_name: String,
    pub tagline: String,
    pub about: String,
    pub services: String,
    pub license_no: String,
    pub phone: String,
    pub whatsapp: String,
    pub email: String,
    pub address: String,
    pub map_url: String,
    pub accent: String,
    /// Listing ids to keep off the public page.
    pub hidden_listings: Vec<i64>,
}

#[derive(Clone, Debug, sqlx::FromRow, Serialize)]
pub struct Site {
    pub owner_id: i64,
    pub slug: String,
    pub published: bool,
    pub company_name: String,
    pub tagline: String,
    pub about: String,
    pub services: String,
    pub license_no: String,
    pub phone: String,
    pub whatsapp: String,
    pub email: String,
    pub address: String,
    pub map_url: String,
    pub accent: String,
    pub has_logo: bool,
}

impl Site {
    /// Non-empty service lines.
    pub fn services(&self) -> Vec<&str> {
        self.services
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect()
    }

    pub fn whatsapp_link(&self) -> Option<String> {
        international(&self.whatsapp).map(|n| format!("https://wa.me/{n}"))
    }

    pub fn phone_link(&self) -> Option<String> {
        international(&self.phone).map(|n| format!("tel:+{n}"))
    }

    pub fn to_input(&self, hidden_listings: Vec<i64>) -> SiteInput {
        SiteInput {
            slug: self.slug.clone(),
            published: self.published,
            company_name: self.company_name.clone(),
            tagline: self.tagline.clone(),
            about: self.about.clone(),
            services: self.services.clone(),
            license_no: self.license_no.clone(),
            phone: self.phone.clone(),
            whatsapp: self.whatsapp.clone(),
            email: self.email.clone(),
            address: self.address.clone(),
            map_url: self.map_url.clone(),
            accent: self.accent.clone(),
            hidden_listings,
        }
    }
}

/// A phone number in international form without "+", assuming Saudi
/// numbers when no country code is given (05xxxxxxxx → 9665xxxxxxxx).
fn international(raw: &str) -> Option<String> {
    let d: String = common::digits::to_ascii_digits(raw)
        .chars()
        .filter(char::is_ascii_digit)
        .collect();
    let d = d.strip_prefix("00").map(str::to_string).unwrap_or(d);
    let n = if d.len() == 10 && d.starts_with("05") {
        format!("966{}", &d[1..])
    } else if d.len() == 9 && d.starts_with('5') {
        format!("966{d}")
    } else {
        d
    };
    (n.len() >= 8).then_some(n)
}

/// What the public may see of one property: never buyer, seller, broker,
/// plot number, income or private notes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PublicListing {
    /// The office's own running number (م), which is also the page address
    /// `/listing/<ref_no>`. 0 on the made-up sample site (no page).
    pub ref_no: i32,
    pub offer_type: String,
    pub location: String,
    pub area: String,
    pub price: String,
    pub rooms: String,
    pub bathrooms: String,
    pub floors: String,
    pub frontages: String,
    /// The day the office added the offer.
    pub listed_on: NaiveDate,
    /// When the row was last saved, in microseconds since 1970.
    #[serde(skip)]
    pub saved_at_micros: i64,
}

impl From<listings::Listing> for PublicListing {
    fn from(l: listings::Listing) -> Self {
        Self {
            ref_no: l.ref_no,
            offer_type: l.offer_type,
            location: l.location,
            area: l.area,
            price: l.price,
            rooms: l.rooms,
            bathrooms: l.bathrooms,
            floors: l.floors,
            frontages: l.frontages,
            listed_on: l.listed_on,
            saved_at_micros: l.version,
        }
    }
}

/// A listing page older than this (since its last save) drops out of search
/// engines until someone touches it again: an offer nobody updated in two
/// months is likely sold or stale.
pub const FRESH_DAYS: i64 = 60;

/// Whether search engines may index a page and list it in the sitemap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Indexing {
    /// `index, follow` and in the sitemap.
    Index,
    /// `noindex, follow`, out of the sitemap, still open to people.
    NoIndex,
}

impl PublicListing {
    /// The quality gate for a listing page. A page is indexed only when it
    /// carries real facts a buyer can compare (offer type, district, area and
    /// price), the office shows its Fal licence (REGA rules for property ads),
    /// and the row was saved in the last [`FRESH_DAYS`]. Free text adds
    /// nothing here: a page of prose with no price stays out.
    pub fn indexing(&self, site: &Site, now: DateTime<Utc>) -> Indexing {
        let facts = [&self.offer_type, &self.location, &self.area, &self.price]
            .iter()
            .all(|f| !f.trim().is_empty());
        let fresh = self
            .saved_at()
            .is_some_and(|saved| now.signed_duration_since(saved) <= TimeDelta::days(FRESH_DAYS));
        if self.ref_no > 0 && facts && fresh && !site.license_no.trim().is_empty() {
            Indexing::Index
        } else {
            Indexing::NoIndex
        }
    }

    /// When the row was last saved.
    pub fn saved_at(&self) -> Option<DateTime<Utc>> {
        DateTime::from_timestamp_micros(self.saved_at_micros)
    }

    /// The page's own address on the site, e.g. `/listing/12`.
    pub fn path(&self) -> String {
        format!("/listing/{}", self.ref_no)
    }

    /// The page title and heading, built only from the listing's own facts,
    /// e.g. "فيلا للبيع في حي النرجس، 360 م²".
    pub fn title(&self) -> String {
        let offer = self.offer_type.trim();
        let place = self.location.trim();
        let mut t = match (offer.is_empty(), place.is_empty()) {
            (false, false) => format!("{offer} في {place}"),
            (false, true) => offer.to_string(),
            (true, false) => format!("عقار في {place}"),
            (true, true) => "عرض عقاري".to_string(),
        };
        if !self.area.trim().is_empty() {
            t.push_str("، ");
            t.push_str(self.area.trim());
        }
        t
    }

    /// One plain sentence of the facts, for the meta description.
    pub fn summary(&self, company: &str) -> String {
        let mut parts = vec![self.title()];
        if !self.price.trim().is_empty() {
            parts.push(format!("السعر {}", self.price.trim()));
        }
        for (label, v) in [
            ("غرف", &self.rooms),
            ("دورات مياه", &self.bathrooms),
            ("أدوار", &self.floors),
        ] {
            if !v.trim().is_empty() {
                parts.push(format!("{label} {}", v.trim()));
            }
        }
        parts.push(format!("لدى {company}"));
        parts.join("، ")
    }
}

/// A published site with the listings it shows.
#[derive(Clone, Debug)]
pub struct PublicSite {
    pub site: Site,
    pub listings: Vec<PublicListing>,
}

/// Addresses kept for the platform itself.
const RESERVED_SLUGS: &[&str] = &[
    "www",
    "api",
    "app",
    "admin",
    "mail",
    "email",
    "smtp",
    "ftp",
    "crm",
    "auth",
    "login",
    "static",
    "assets",
    "cdn",
    "help",
    "support",
    "blog",
    "status",
    "dev",
    "staging",
    "test",
    "aqrgo",
    "dashboard",
    "account",
    "site",
    "sites",
    "s",
];

/// Checks an address: 3 to 30 of a-z, 0-9 and "-", not at either end.
pub fn clean_slug(raw: &str) -> Result<String, &'static str> {
    let s = raw.trim().to_lowercase();
    let ok_chars = s
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !(3..=30).contains(&s.len()) || !ok_chars || s.starts_with('-') || s.ends_with('-') {
        return Err("العنوان من ٣ إلى ٣٠ حرفاً إنجليزياً صغيراً أو أرقام أو شرطة (-)");
    }
    if RESERVED_SLUGS.contains(&s.as_str()) {
        return Err("هذا العنوان محجوز، اختر عنواناً آخر");
    }
    Ok(s)
}

fn clean_accent(raw: &str) -> String {
    let a = raw.trim().to_lowercase();
    let hex = a.strip_prefix('#').unwrap_or("");
    if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        a
    } else {
        DEFAULT_ACCENT.to_string()
    }
}

/// The most characters each site field keeps, as `(form name, max)`. The
/// settings form puts the same numbers in `maxlength`.
pub const SITE_FIELD_MAX: &[(&str, usize)] = &[
    ("company_name", 120),
    ("tagline", 200),
    ("about", 4000),
    ("services", 2000),
    ("license_no", 40),
    ("phone", 30),
    ("whatsapp", 30),
    ("email", 200),
    ("address", 300),
    ("map_url", 2000),
];

/// The most characters site field `name` keeps.
pub fn site_field_max(name: &str) -> usize {
    SITE_FIELD_MAX
        .iter()
        .find(|(n, _)| *n == name)
        .map_or(200, |(_, max)| *max)
}

impl SiteInput {
    /// Trims every field, cuts each to [`SITE_FIELD_MAX`] (a novel pasted into
    /// "about" never lands on the public page), checks the address, and drops
    /// values that are not safe to put into the page (colour, map link).
    pub fn normalized(mut self) -> Result<Self, &'static str> {
        self.slug = clean_slug(&self.slug)?;
        for (name, f) in [
            ("company_name", &mut self.company_name),
            ("tagline", &mut self.tagline),
            ("about", &mut self.about),
            ("services", &mut self.services),
            ("license_no", &mut self.license_no),
            ("phone", &mut self.phone),
            ("whatsapp", &mut self.whatsapp),
            ("email", &mut self.email),
            ("address", &mut self.address),
            ("map_url", &mut self.map_url),
        ] {
            *f = common::text::clip(f.trim(), site_field_max(name));
        }
        self.license_no = common::digits::to_ascii_digits(&self.license_no);
        self.accent = clean_accent(&self.accent);
        if !self.map_url.starts_with("https://") {
            self.map_url.clear();
        }
        let plain_email = self.email.split_once('@').is_some_and(|(user, domain)| {
            !user.is_empty()
                && domain.contains('.')
                && !self
                    .email
                    .contains(|c: char| c.is_whitespace() || "?&#/:,;<>\"'".contains(c))
        });
        if !plain_email {
            self.email.clear();
        }
        if self.published && self.company_name.is_empty() {
            return Err("اكتب اسم المكتب قبل نشر الموقع");
        }
        Ok(self)
    }
}

/// The picture types a logo may be, recognised by their first bytes.
/// SVG is refused on purpose: it can carry scripts.
pub fn logo_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// A stored logo: the picture and its content type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Logo(pub Vec<u8>, pub String);

impl Logo {
    pub(crate) fn from_row(row: Option<(Option<Vec<u8>>, Option<String>)>) -> Option<Self> {
        match row {
            Some((Some(bytes), Some(content_type))) => Some(Logo(bytes, content_type)),
            _ => None,
        }
    }
}

/// Largest logo accepted, in bytes.
pub const MAX_LOGO_BYTES: usize = 512 * 1024;

/// The site address in `host` if it is one label under `base_domain`
/// (`alnukhba.aqrgo.com` → `alnukhba`). Says nothing about whether it exists.
pub fn slug_in_host(host: &str, base_domain: &str) -> Option<String> {
    let host = host.trim().to_lowercase();
    let host = host.split(':').next().unwrap_or("");
    let label = host.strip_suffix(&format!(".{}", base_domain.to_lowercase()))?;
    if label.contains('.') {
        return None;
    }
    clean_slug(label).ok()
}
