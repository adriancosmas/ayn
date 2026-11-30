//! Extract a page title and favicon URL from fetched HTML.
//!
//! Network access is the caller's job; this only parses.

use scraper::{Html, Selector};
use url::Url;

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LinkMeta {
    pub title: Option<String>,
    pub favicon: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

fn sel(s: &str) -> Selector {
    Selector::parse(s).expect("static selector")
}

fn clean(s: &str) -> Option<String> {
    let t = s.split_whitespace().collect::<Vec<_>>().join(" ");
    (!t.is_empty()).then_some(t)
}

/// `page` is the final URL after redirects; relative favicon paths resolve
/// against it (or against `<base href>` when present).
pub fn parse(html: &str, page: &Url) -> LinkMeta {
    let doc = Html::parse_document(html);

    let meta = |attr: &str, key: &str| {
        doc.select(&sel(&format!(r#"meta[{attr}="{key}"]"#)))
            .find_map(|m| m.value().attr("content").and_then(clean))
    };

    let title = meta("property", "og:title")
        .or_else(|| meta("name", "twitter:title"))
        .or_else(|| doc.select(&sel("title")).next().and_then(|t| clean(&t.text().collect::<String>())));

    let description = meta("property", "og:description")
        .or_else(|| meta("name", "description"))
        .or_else(|| meta("name", "twitter:description"));

    let base = doc
        .select(&sel("base[href]"))
        .next()
        .and_then(|b| page.join(b.value().attr("href")?).ok())
        .unwrap_or_else(|| page.clone());

    // Prefer the largest declared icon; `apple-touch-icon` is usually 180px.
    let favicon = doc
        .select(&sel("link[rel][href]"))
        .filter_map(|l| {
            let rel = l.value().attr("rel")?.to_ascii_lowercase();
            let is_icon = rel.split_whitespace().any(|r| r == "icon" || r == "apple-touch-icon");
            if !is_icon {
                return None;
            }
            let href = base.join(l.value().attr("href")?).ok()?;
            let size = l
                .value()
                .attr("sizes")
                .and_then(|s| s.split(['x', 'X']).next()?.parse::<u32>().ok())
                .unwrap_or(if rel.contains("apple-touch-icon") { 180 } else { 16 });
            Some((size, href))
        })
        .filter(|(_, u)| matches!(u.scheme(), "http" | "https" | "data"))
        .max_by_key(|(size, _)| *size)
        .map(|(_, u)| u)
        .or_else(|| page.join("/favicon.ico").ok())
        .map(String::from);

    LinkMeta { title, favicon, description }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> Url {
        Url::parse("https://example.com/blog/post").unwrap()
    }

    #[test]
    fn og_title_and_largest_icon() {
        let html = r#"<html><head>
            <title>Plain</title>
            <meta name="description" content="A  short summary.">
            <meta property="og:title" content="  Open   Graph ">
            <link rel="icon" href="/fav-16.png" sizes="16x16">
            <link rel="icon" href="fav-64.png" sizes="64x64">
        </head></html>"#;
        let m = parse(html, &page());
        assert_eq!(m.title.as_deref(), Some("Open Graph"));
        assert_eq!(m.description.as_deref(), Some("A short summary."));
        assert_eq!(m.favicon.as_deref(), Some("https://example.com/blog/fav-64.png"));
    }

    #[test]
    fn falls_back_to_title_and_favicon_ico() {
        let m = parse("<title>\n Hello \n</title>", &page());
        assert_eq!(m.title.as_deref(), Some("Hello"));
        assert_eq!(m.favicon.as_deref(), Some("https://example.com/favicon.ico"));
    }

    #[test]
    fn rejects_javascript_icon_href() {
        let m = parse(r#"<link rel="icon" href="javascript:alert(1)">"#, &page());
        assert_eq!(m.favicon.as_deref(), Some("https://example.com/favicon.ico"));
    }
}
