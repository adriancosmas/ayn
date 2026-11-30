//! Local favicon cache. Bookmarks store the favicon URL (which syncs); each
//! device downloads the image once and keeps a PNG copy on disk for rendering.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail};

const MAX_ICON: u64 = 512 * 1024;

fn cache_dir() -> PathBuf {
    dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("ayn").join("favicons")
}

fn key(url: &str) -> String {
    let mut h = DefaultHasher::new();
    url.hash(&mut h);
    format!("{:016x}", h.finish())
}

/// Cached file for `url`, if it was downloaded before.
pub fn cached(url: &str) -> Option<PathBuf> {
    let dir = cache_dir();
    let k = key(url);
    ["png", "svg"].iter().map(|ext| dir.join(format!("{k}.{ext}"))).find(|p| p.exists())
}

/// Download and cache. Blocking: call from a background task.
pub fn download(url: &str) -> Result<PathBuf> {
    if let Some(p) = cached(url) {
        return Ok(p);
    }
    let bytes = if let Some(data) = url.strip_prefix("data:") {
        decode_data_url(data)?
    } else {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(10)))
            .build()
            .into();
        let mut buf = Vec::new();
        agent
            .get(url)
            .call()?
            .into_body()
            .into_reader()
            .take(MAX_ICON)
            .read_to_end(&mut buf)?;
        buf
    };

    let dir = cache_dir();
    std::fs::create_dir_all(&dir)?;
    let k = key(url);

    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(256)]).to_ascii_lowercase();
    if head.contains("<svg") || head.contains("<?xml") {
        let path = dir.join(format!("{k}.svg"));
        std::fs::write(&path, &bytes)?;
        return Ok(path);
    }
    // ICO and the rest are re-encoded so the renderer only sees PNG.
    let img = image::load_from_memory(&bytes).context("unsupported favicon format")?;
    let path = dir.join(format!("{k}.png"));
    img.save_with_format(&path, image::ImageFormat::Png)?;
    Ok(path)
}

fn decode_data_url(data: &str) -> Result<Vec<u8>> {
    let Some((meta, payload)) = data.split_once(',') else { bail!("bad data URL") };
    if !meta.ends_with(";base64") {
        return Ok(payload.as_bytes().to_vec());
    }
    base64_decode(payload)
}

fn base64_decode(s: &str) -> Result<Vec<u8>> {
    fn val(c: u8) -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        } as u32)
    }
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=') {
        acc = (acc << 6) | val(c).context("bad base64")?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64() {
        assert_eq!(base64_decode("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(decode_data_url("text/plain,hi").unwrap(), b"hi");
    }
}
