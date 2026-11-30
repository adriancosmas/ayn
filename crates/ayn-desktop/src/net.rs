//! Blocking network calls. Run them on GPUI's background executor, never on
//! the UI thread.

use std::time::Duration;

use anyhow::{Context, Result, bail};
use ayn_core::linkmeta::{self, LinkMeta};
use ayn_core::sync::{PullResponse, PushRequest, PushResponse};
use ureq::ResponseExt;
use url::Url;

use crate::store::Store;

const TIMEOUT: Duration = Duration::from_secs(15);
const MAX_HTML: u64 = 1024 * 1024;

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .user_agent("ayn-desktop/0.1")
        .build()
        .into()
}

/// Server settings. Read from `AYN_SERVER` and `AYN_TOKEN`; sync is off when
/// either is missing.
#[derive(Clone, Debug)]
pub struct SyncConfig {
    pub server: String,
    pub token: String,
}

impl SyncConfig {
    pub fn from_env() -> Option<Self> {
        let server = std::env::var("AYN_SERVER").ok().filter(|s| !s.is_empty())?;
        let token = std::env::var("AYN_TOKEN").ok().filter(|s| !s.is_empty())?;
        Some(Self { server: server.trim_end_matches('/').to_owned(), token })
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SyncReport {
    pub pushed: usize,
    pub pulled: usize,
}

/// Push local changes, then pull everything new from the server.
pub fn sync_once(store: &Store, cfg: &SyncConfig) -> Result<SyncReport> {
    let agent = agent();
    let auth = format!("Bearer {}", cfg.token);
    let mut report = SyncReport::default();

    let dirty = store.dirty()?;
    if !dirty.is_empty() {
        let stamps: Vec<_> = dirty.iter().map(|r| (r.id, r.hlc)).collect();
        let _: PushResponse = agent
            .post(format!("{}/api/sync/push", cfg.server))
            .header("Authorization", &auth)
            .send_json(&PushRequest { records: dirty })
            .context("push")?
            .body_mut()
            .read_json()?;
        // Rejected records were older than the server copy; the pull below
        // brings the newer one, so they are clean either way.
        store.mark_clean(&stamps)?;
        report.pushed = stamps.len();
    }

    loop {
        let page: PullResponse = agent
            .get(format!("{}/api/sync/pull", cfg.server))
            .query("since", store.cursor()?.to_string())
            .header("Authorization", &auth)
            .call()
            .context("pull")?
            .body_mut()
            .read_json()?;
        report.pulled += store.apply_remote(&page.records)?;
        store.set_cursor(page.cursor)?;
        if !page.more {
            break;
        }
    }
    Ok(report)
}

/// Fetch a page directly and read its title and favicon. The desktop fetches
/// for itself (no CORS), so bookmarks to local dev servers work too.
pub fn fetch_link_meta(raw: &str) -> Result<LinkMeta> {
    let url = Url::parse(raw).context("invalid URL")?;
    if !matches!(url.scheme(), "http" | "https") {
        bail!("only http and https links can be fetched");
    }
    let mut resp = agent().get(url.as_str()).header("Accept", "text/html,*/*;q=0.5").call()?;
    // `ureq` follows redirects; resolve relative icons against the final URL.
    let final_url = resp
        .get_uri()
        .to_string()
        .parse::<Url>()
        .unwrap_or(url);
    let is_html = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .is_none_or(|ct| ct.contains("html"));
    if !is_html {
        return Ok(linkmeta::parse("", &final_url));
    }
    let body = resp.body_mut().with_config().limit(MAX_HTML).lossy_utf8(true).read_to_string()?;
    Ok(linkmeta::parse(&body, &final_url))
}
