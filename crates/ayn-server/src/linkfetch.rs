//! Fetch a bookmarked page and extract its title and favicon.
//!
//! This endpoint makes the server request arbitrary URLs, so it guards against
//! SSRF: every hop (including redirects) must resolve only to public IPs, and
//! the connection is pinned to the address that was checked, so a DNS answer
//! that changes between check and connect cannot reach an internal host.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use ayn_core::linkmeta::{self, LinkMeta};
use reqwest::header::{CONTENT_TYPE, LOCATION};
use reqwest::redirect::Policy;
use url::Url;

const MAX_REDIRECTS: usize = 5;
const MAX_BODY: usize = 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(10);
const USER_AGENT: &str = "ayn-linkmeta/0.1";

#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    #[error("invalid URL")]
    BadUrl,
    #[error("only http and https URLs are supported")]
    BadScheme,
    #[error("URL resolves to a private or reserved address")]
    Blocked,
    #[error("could not resolve host")]
    Dns,
    #[error("too many redirects")]
    TooManyRedirects,
    #[error("page returned HTTP {0}")]
    Status(u16),
    #[error("request failed: {0}")]
    Http(#[from] reqwest::Error),
}

pub async fn fetch(raw: &str) -> Result<LinkMeta, FetchError> {
    let mut url = Url::parse(raw).map_err(|_| FetchError::BadUrl)?;

    for _ in 0..=MAX_REDIRECTS {
        let addr = check(&url).await?;
        let host = url.host_str().ok_or(FetchError::BadUrl)?.to_owned();
        let client = reqwest::Client::builder()
            .redirect(Policy::none())
            .timeout(TIMEOUT)
            .user_agent(USER_AGENT)
            .resolve(&host, addr)
            .build()?;

        let mut resp = client.get(url.clone()).header("accept", "text/html,*/*;q=0.5").send().await?;
        let status = resp.status();

        if status.is_redirection() {
            let loc = resp
                .headers()
                .get(LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or(FetchError::Status(status.as_u16()))?;
            url = url.join(loc).map_err(|_| FetchError::BadUrl)?;
            continue;
        }
        if !status.is_success() {
            return Err(FetchError::Status(status.as_u16()));
        }

        let is_html = resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_none_or(|ct| ct.contains("html"));
        if !is_html {
            // PDFs, images, etc.: no title to read, but the site favicon still applies.
            return Ok(linkmeta::parse("", &url));
        }

        let mut body = Vec::new();
        while let Some(chunk) = resp.chunk().await? {
            let room = MAX_BODY - body.len();
            body.extend_from_slice(&chunk[..chunk.len().min(room)]);
            if body.len() >= MAX_BODY {
                break; // <head> is near the top; the rest is not needed.
            }
        }
        return Ok(linkmeta::parse(&String::from_utf8_lossy(&body), &url));
    }
    Err(FetchError::TooManyRedirects)
}

/// Validate scheme and resolve the host. Returns the address to pin the
/// connection to; fails if any resolved address is not public.
async fn check(url: &Url) -> Result<SocketAddr, FetchError> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err(FetchError::BadScheme);
    }
    let host = url.host_str().ok_or(FetchError::BadUrl)?;
    let port = url.port_or_known_default().ok_or(FetchError::BadUrl)?;
    // `host_str` keeps brackets on IPv6 literals; lookup_host wants them off.
    let host = host.trim_start_matches('[').trim_end_matches(']');

    let addrs: Vec<SocketAddr> =
        tokio::net::lookup_host((host, port)).await.map_err(|_| FetchError::Dns)?.collect();
    if addrs.is_empty() {
        return Err(FetchError::Dns);
    }
    if addrs.iter().any(|a| !is_public(a.ip())) {
        return Err(FetchError::Blocked);
    }
    Ok(addrs[0])
}

pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => is_public_v4(v4),
            None => is_public_v6(v6),
        },
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || ip.is_multicast()
        || a == 0
        || (a == 100 && (64..128).contains(&b)) // carrier-grade NAT
        || (a == 192 && b == 0 && ip.octets()[2] == 0) // IETF protocol assignments
        || (a == 198 && (b == 18 || b == 19)) // benchmarking
        || a >= 240) // reserved
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    let s0 = ip.segments()[0];
    !(ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (s0 & 0xfe00) == 0xfc00 // unique local
        || (s0 & 0xffc0) == 0xfe80 // link local
        || (s0 == 0x2001 && ip.segments()[1] == 0x0db8) // documentation
        || (s0 == 0x0064 && ip.segments()[1] == 0xff9b)) // NAT64, embeds v4
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_addresses() {
        for s in ["127.0.0.1", "10.1.2.3", "172.16.0.1", "192.168.1.1", "169.254.169.254",
                  "100.64.0.1", "0.0.0.0", "::1", "fd00::1", "fe80::1", "::ffff:127.0.0.1"] {
            assert!(!is_public(s.parse().unwrap()), "{s} should be blocked");
        }
        for s in ["1.1.1.1", "93.184.216.34", "2606:4700:4700::1111"] {
            assert!(is_public(s.parse().unwrap()), "{s} should be allowed");
        }
    }

    #[tokio::test]
    async fn refuses_internal_and_non_http() {
        assert!(matches!(fetch("http://127.0.0.1:7878/").await, Err(FetchError::Blocked)));
        assert!(matches!(fetch("http://[::1]/").await, Err(FetchError::Blocked)));
        assert!(matches!(fetch("http://localhost/").await, Err(FetchError::Blocked)));
        assert!(matches!(fetch("file:///etc/passwd").await, Err(FetchError::BadScheme)));
        assert!(matches!(fetch("not a url").await, Err(FetchError::BadUrl)));
    }
}
