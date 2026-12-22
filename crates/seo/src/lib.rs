//! What search engines and AI assistants read about aqrgo.com: `robots.txt`,
//! `sitemap.xml`, `llms.txt`, the share image, structured data (JSON-LD) and
//! the `noindex` header on every page that is not public.
//!
//! Agents' own sites (`<slug>.aqrgo.com`) are answered by the `sites` module
//! before any of this runs, so nothing here touches them.

use axum::{
    extract::Request,
    http::{header, HeaderValue},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use serde_json::{json, Value};

/// The pages on the main host that search engines may index. Everything else
/// (sign-in, the listings table, account, team, API) gets `noindex`.
pub const INDEXABLE: &[&str] = &["/", "/privacy"];

/// The App Store page of the iPhone app (App Store Connect app 6835524535).
pub const APP_STORE_URL: &str = "https://apps.apple.com/app/id6835524535";

/// The one-line Arabic description used in the page meta, share cards,
/// structured data and llms.txt, so every reader sees the same words.
pub const DESCRIPTION_AR: &str = "دفتر عروضك العقارية: الصق رسالة العرض من واتساب أو تيليجرام، ويطلع لك الحي والمخطط والقطعة والمساحة والسعر في جدولك. على الويب والآيفون وسطح المكتب.";

/// The same line in English, for assistants that answer from English sources.
pub const DESCRIPTION_EN: &str = "AQRGO is a listings book for Saudi real estate brokers: paste or forward a property offer from WhatsApp or Telegram and it becomes a tidy row (offer type, district, scheme, plot, area, price) in your own table. Web, iPhone and desktop apps, Arabic first.";

const OG_PNG: &[u8] = include_bytes!("../static/og.png");

/// A question and its answer, shown on the page and repeated in FAQPage data.
#[derive(Debug, Clone, Copy)]
pub struct Faq {
    pub question: &'static str,
    pub answer: &'static str,
}

/// The public address the site is served at, e.g. `https://aqrgo.com`.
#[derive(Debug, Clone)]
pub struct Site {
    base: String,
}

impl Site {
    pub fn new(public_url: &str) -> Self {
        Self {
            base: public_url.trim_end_matches('/').to_string(),
        }
    }

    /// The address without a trailing slash.
    pub fn base(&self) -> &str {
        &self.base
    }
}

/// `/robots.txt`, `/sitemap.xml`, `/llms.txt` and `/static/og.png`.
pub fn router(site: Site) -> Router {
    let robots = robots_txt(&site);
    let sitemap = sitemap_xml(&site);
    let llms = llms_txt(&site);
    Router::new()
        .route(
            "/robots.txt",
            get(move || async move { text("text/plain; charset=utf-8", robots) }),
        )
        .route(
            "/sitemap.xml",
            get(move || async move { text("application/xml; charset=utf-8", sitemap) }),
        )
        .route(
            "/llms.txt",
            get(move || async move { text("text/plain; charset=utf-8", llms) }),
        )
        .route("/static/og.png", get(og_png))
}

fn text(content_type: &'static str, body: String) -> Response {
    (
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, "public, max-age=3600"),
        ],
        body,
    )
        .into_response()
}

async fn og_png() -> Response {
    (
        [
            (header::CONTENT_TYPE, "image/png"),
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        OG_PNG,
    )
        .into_response()
}

/// Search and AI crawlers named one by one, so allowing them is a visible
/// choice (Nasser, 2026-12-22: "Apply it" on the SEO plan, AI crawlers in).
const CRAWLERS: &[&str] = &[
    "*",
    "Googlebot",
    "Google-Extended",
    "Bingbot",
    "Applebot",
    "Applebot-Extended",
    "OAI-SearchBot",
    "ChatGPT-User",
    "GPTBot",
    "Claude-SearchBot",
    "Claude-User",
    "ClaudeBot",
    "PerplexityBot",
    "Perplexity-User",
    "meta-webindexer",
    "meta-externalagent",
    "meta-externalfetcher",
];

/// Private areas: they only redirect to sign-in, so crawling them is waste.
/// `/login` stays crawlable so its `noindex` header is seen. `/site$` ends
/// with `$` so it doesn't also block `/sitemap.xml`.
const DISALLOW: &[&str] = &[
    "/account",
    "/api/",
    "/auth/",
    "/export.csv",
    "/join/",
    "/listings",
    "/rows",
    "/site$",
    "/team",
];

pub fn robots_txt(site: &Site) -> String {
    let mut out = String::from(
        "# AQRGO: search engines and AI assistants are welcome on the public pages.\n",
    );
    for agent in CRAWLERS {
        out.push_str("User-agent: ");
        out.push_str(agent);
        out.push('\n');
    }
    out.push_str("Allow: /\n");
    for path in DISALLOW {
        out.push_str("Disallow: ");
        out.push_str(path);
        out.push('\n');
    }
    out.push_str("\nSitemap: ");
    out.push_str(&site.base);
    out.push_str("/sitemap.xml\n");
    out
}

pub fn sitemap_xml(site: &Site) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n",
    );
    for path in INDEXABLE {
        out.push_str("  <url><loc>");
        out.push_str(&site.base);
        out.push_str(path);
        out.push_str("</loc></url>\n");
    }
    out.push_str("</urlset>\n");
    out
}

pub fn llms_txt(site: &Site) -> String {
    let b = &site.base;
    format!(
        "# AQRGO\n\n\
> {DESCRIPTION_AR}\n\
>\n\
> {DESCRIPTION_EN}\n\n\
## ما هو AQRGO\n\n\
- للوسطاء والمكاتب العقارية في السعودية.\n\
- تعيد توجيه رسالة العرض لبوت AQRGO على واتساب أو تلصقها في تيليجرام أو في الموقع، كما هي وبالعربي العامي.\n\
- الذكاء الاصطناعي يوزعها على الأعمدة: نوع العرض، الحي، المخطط، القطعة، المساحة، الواجهات والشوارع، السعر.\n\
- تراجع الصف وتأكده قبل الحفظ، وتغير حالة العرض: متاح، محجوز، مباع.\n\
- كل عرض مؤرخ هجري وميلادي، والبحث يصفي الجدول وأنت تكتب.\n\
- موقع عام لمكتبك يعرض العروض اللي تختارها فقط، وفريق المكتب يشارك نفس الدفتر.\n\
- الدخول بحساب Google أو برمز على البريد أو بحساب Apple، وكلها لنفس الحساب.\n\
- متوافق مع نظام حماية البيانات الشخصية السعودي (PDPL): تصدير بياناتك وحذف حسابك من الإعدادات.\n\n\
## Pages\n\n\
- [AQRGO (الصفحة الرئيسية)]({b}/): what it does, how it works, questions and answers\n\
- [سياسة الخصوصية / Privacy policy]({b}/privacy)\n\
- [تطبيق الآيفون / iPhone app]({APP_STORE_URL})\n\
- [تسجيل الدخول / Sign in]({b}/login)\n"
    )
}

/// JSON-LD for the front page: the organization, the website, the app and
/// its questions. Returned as text that is safe inside `<script>`.
pub fn landing_json_ld(site: &Site, faq: &[Faq]) -> String {
    let b = &site.base;
    let org = format!("{b}/#org");
    let questions: Vec<Value> = faq
        .iter()
        .map(|f| {
            json!({
                "@type": "Question",
                "name": f.question,
                "acceptedAnswer": { "@type": "Answer", "text": f.answer },
            })
        })
        .collect();
    let data = json!({
        "@context": "https://schema.org",
        "@graph": [
            {
                "@type": "Organization",
                "@id": org,
                "name": "AQRGO",
                "url": format!("{b}/"),
                "logo": format!("{b}/static/logo.png"),
                "description": DESCRIPTION_AR,
                "sameAs": [APP_STORE_URL],
            },
            {
                "@type": "WebSite",
                "@id": format!("{b}/#site"),
                "name": "AQRGO",
                "url": format!("{b}/"),
                "inLanguage": "ar",
                "publisher": { "@id": org },
            },
            {
                "@type": "SoftwareApplication",
                "name": "AQRGO",
                "url": format!("{b}/"),
                "applicationCategory": "BusinessApplication",
                "operatingSystem": "Web, iOS, macOS, Windows",
                "inLanguage": "ar",
                "description": DESCRIPTION_AR,
                "image": format!("{b}/static/og.png"),
                "publisher": { "@id": org },
            },
            {
                "@type": "FAQPage",
                "mainEntity": questions,
            },
        ],
    });
    script_safe(&data)
}

/// JSON text that can't close the `<script>` it sits in.
fn script_safe(v: &Value) -> String {
    v.to_string()
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
}

/// Adds `X-Robots-Tag: noindex` to every HTML page on the main host that is
/// not in [`INDEXABLE`], so sign-in, invites and private pages never show up
/// in search even when something links to them.
pub async fn noindex_private(req: Request, next: Next) -> Response {
    let public = INDEXABLE.contains(&req.uri().path());
    let mut res = next.run(req).await;
    let html = res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("text/html"));
    if html && !public {
        res.headers_mut()
            .entry("x-robots-tag")
            .or_insert(HeaderValue::from_static("noindex"));
    }
    res
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::*;
    use axum::{body::Body, http::StatusCode, middleware, response::Html};
    use tower::ServiceExt;

    fn site() -> Site {
        Site::new("https://aqrgo.com/")
    }

    #[test]
    fn robots_lets_search_and_ai_crawlers_in_and_points_to_the_sitemap() {
        let r = robots_txt(&site());
        for bot in [
            "User-agent: *",
            "User-agent: GPTBot",
            "User-agent: ClaudeBot",
            "User-agent: PerplexityBot",
            "User-agent: Google-Extended",
            "User-agent: OAI-SearchBot",
        ] {
            assert!(r.contains(bot), "missing {bot}");
        }
        assert!(r.contains("Allow: /\n"));
        assert!(r.contains("Disallow: /account\n"));
        assert!(r.contains("Sitemap: https://aqrgo.com/sitemap.xml\n"));
        // One group: every named crawler gets the same rules as `*`.
        assert_eq!(r.matches("Allow: /\n").count(), 1);
        // Nothing public is blocked by a prefix rule.
        for line in r.lines().filter_map(|l| l.strip_prefix("Disallow: ")) {
            for public in
                INDEXABLE
                    .iter()
                    .chain(&["/sitemap.xml", "/llms.txt", "/static/og.png", "/login"])
            {
                let blocked = match line.strip_suffix('$') {
                    Some(exact) => *public == exact,
                    None => public.starts_with(line),
                };
                assert!(!blocked, "{line} blocks {public}");
            }
        }
    }

    #[test]
    fn sitemap_lists_the_public_pages_with_full_addresses() {
        let s = sitemap_xml(&site());
        assert!(s.contains("<loc>https://aqrgo.com/</loc>"));
        assert!(s.contains("<loc>https://aqrgo.com/privacy</loc>"));
        assert!(!s.contains("login"));
    }

    #[test]
    fn llms_txt_describes_aqrgo_without_the_crm_label() {
        let l = llms_txt(&site());
        assert!(l.starts_with("# AQRGO\n"));
        assert!(l.contains("دفتر عروضك العقارية"));
        assert!(l.contains("https://aqrgo.com/privacy"));
        assert!(!l.to_lowercase().contains("crm"));
    }

    #[test]
    fn json_ld_is_valid_and_cannot_break_out_of_its_script_tag() {
        let faq = [Faq {
            question: "س؟ </script>",
            answer: "ج & <b>",
        }];
        let text = landing_json_ld(&site(), &faq);
        assert!(!text.contains('<'));
        let v: Value = serde_json::from_str(&text).unwrap();
        let graph = v["@graph"].as_array().unwrap();
        let types: Vec<&str> = graph.iter().map(|n| n["@type"].as_str().unwrap()).collect();
        assert_eq!(
            types,
            ["Organization", "WebSite", "SoftwareApplication", "FAQPage"]
        );
        assert_eq!(graph[3]["mainEntity"][0]["name"], "س؟ </script>");
        assert_eq!(graph[0]["url"], "https://aqrgo.com/");
    }

    async fn page() -> Html<&'static str> {
        Html("<p>hi</p>")
    }

    async fn header_for(path: &str) -> Option<String> {
        let app = Router::new()
            .route("/", get(page))
            .route("/privacy", get(page))
            .route("/login", get(page))
            .merge(router(site()))
            .layer(middleware::from_fn(noindex_private));
        let res = app
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        res.headers()
            .get("x-robots-tag")
            .map(|v| v.to_str().unwrap().to_string())
    }

    #[tokio::test]
    async fn only_private_html_pages_get_noindex() {
        assert_eq!(header_for("/").await, None);
        assert_eq!(header_for("/privacy").await, None);
        assert_eq!(header_for("/login").await.as_deref(), Some("noindex"));
        assert_eq!(header_for("/robots.txt").await, None);
        assert_eq!(header_for("/static/og.png").await, None);
    }
}
