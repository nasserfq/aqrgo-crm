//! Helpers shared by the server-rendered pages of every module.

use askama::Template;

/// Renders an Askama template into an HTML string, or a plain error page.
pub fn render<T: Template>(t: &T) -> Result<String, String> {
    t.render().map_err(|e| format!("template error: {e}"))
}

/// Navigation item highlighted in the shared layout.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Nav {
    Listings,
    Site,
    Team,
    Account,
    None,
}

/// The shared stylesheet, served at `/static/app.css`. The Mac app's look
/// (`mac.css`) rides along; it only applies under `<html data-shell="mac">`.
pub const CSS: &str = concat!(
    include_str!("../static/app.css"),
    "\n",
    include_str!("../static/mac.css")
);

/// A fingerprint of [`CSS`]. Pages link `app.css?v={CSS_VERSION}` so a new
/// deploy is picked up at once while browsers may cache each version forever.
pub const CSS_VERSION: u64 = fnv1a(CSS.as_bytes());

const fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut i = 0;
    while i < bytes.len() {
        hash ^= bytes[i] as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
        i += 1;
    }
    hash
}

#[derive(Template)]
#[template(path = "not_found.html")]
struct NotFoundPage;

#[derive(Template)]
#[template(path = "error.html")]
struct ErrorPage<'a> {
    title: &'a str,
    message: &'a str,
}

/// A styled Arabic page for a request that went wrong, with a way home and back.
pub fn error_html(title: &str, message: &str) -> String {
    render(&ErrorPage { title, message }).unwrap_or_else(|_| {
        format!("<!doctype html><html lang=\"ar\" dir=\"rtl\"><meta charset=\"utf-8\"><h1>{title}</h1><p>{message}</p><p><a href=\"/\">الصفحة الرئيسية</a></p></html>")
    })
}

/// The site's "page not found" page, in Arabic, styled, with a way home.
pub fn not_found_html() -> String {
    render(&NotFoundPage).unwrap_or_else(|_| {
        "<!doctype html><html lang=\"ar\" dir=\"rtl\"><meta charset=\"utf-8\"><h1>الصفحة غير موجودة</h1><p><a href=\"/\">الصفحة الرئيسية</a></p></html>".to_string()
    })
}
