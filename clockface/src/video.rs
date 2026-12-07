//! Optional video window for the landscape TV layout (issue #76).
//!
//! Off unless `CLOCKFACE_VIDEO` is set. The Pi never decodes video: it only
//! tells clients what to play (`/api/v1/video`) and serves a local file
//! (`/api/v1/video.mp4`, with HTTP byte ranges). The TV page plays it in an
//! HTML5 `<video>` under a plate whose middle is transparent
//! (`/api/v1/plate.png?window=1`), over the backdrop (`/api/v1/backdrop.png`).
//!
//! * `CLOCKFACE_VIDEO=/usr/local/share/clockface/video/clip.mp4` (a local
//!   file, served by the API) or `http://...` (played straight from there).
//!   Unset, empty, `0`, `off` or `none`: no video.
//! * `CLOCKFACE_VIDEO_KEY=green` (or `#rrggbb`) turns on the chroma key for
//!   green-screen clips. Unset or `off`: the clip is shown as is.
//! * `CLOCKFACE_VIDEO_LOOP=0` plays once instead of looping.
//!
//! Video files are runtime assets and never part of the repository.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::TcpStream;
use std::path::PathBuf;

/// Where runtime clips live on the Pi.
pub const VIDEO_DIR: &str = "/usr/local/share/clockface/video";

fn env(key: &str) -> Option<String> {
    let v = std::env::var(key).ok()?;
    let v = v.trim();
    if v.is_empty()
        || matches!(
            v.to_ascii_lowercase().as_str(),
            "0" | "off" | "none" | "false" | "no"
        )
    {
        None
    } else {
        Some(v.to_owned())
    }
}

/// The configured source, if any.
pub fn source() -> Option<String> {
    env("CLOCKFACE_VIDEO")
}

/// The configured source when it is a file on this host.
pub fn local_file() -> Option<PathBuf> {
    let src = source()?;
    if src.starts_with("http://") || src.starts_with("https://") {
        return None;
    }
    let path = PathBuf::from(&src);
    let path = if path.is_absolute() {
        path
    } else {
        PathBuf::from(VIDEO_DIR).join(path)
    };
    path.is_file().then_some(path)
}

/// Key color as `#rrggbb`, or `None` when keying is off. `green` is `#00ff00`.
pub fn key_color() -> Option<String> {
    let k = env("CLOCKFACE_VIDEO_KEY")?;
    let k = k.to_ascii_lowercase();
    match k.as_str() {
        "green" | "on" | "1" | "true" | "yes" => Some("#00ff00".into()),
        "blue" => Some("#0000ff".into()),
        _ => {
            let hex = k.trim_start_matches('#');
            (hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()))
                .then(|| format!("#{hex}"))
        }
    }
}

/// `/api/v1/video`: what the TV should play. `url` is null when video is off.
pub fn config_json() -> serde_json::Value {
    let url = match source() {
        Some(src) if src.starts_with("http://") || src.starts_with("https://") => Some(src),
        Some(_) => local_file().map(|_| "/api/v1/video.mp4".to_owned()),
        None => None,
    };
    serde_json::json!({
        "api_version": crate::api::API_VERSION,
        "url": url,
        "key": key_color(),
        "loop": std::env::var("CLOCKFACE_VIDEO_LOOP")
            .map(|v| !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
            .unwrap_or(true),
    })
}

/// Parses `bytes=a-b`, `bytes=a-` and `bytes=-n` against a file of `len` bytes.
pub fn parse_range(header: &str, len: u64) -> Option<(u64, u64)> {
    let spec = header.trim().strip_prefix("bytes=")?;
    let first = spec.split(',').next()?.trim();
    let (a, b) = first.split_once('-')?;
    if len == 0 {
        return None;
    }
    let (start, end) = if a.is_empty() {
        let n: u64 = b.parse().ok()?;
        (len.saturating_sub(n), len - 1)
    } else {
        let start: u64 = a.parse().ok()?;
        let end = if b.is_empty() {
            len - 1
        } else {
            b.parse::<u64>().ok()?.min(len - 1)
        };
        (start, end)
    };
    (start <= end && start < len).then_some((start, end))
}

/// Streams the file, honoring one byte range, in 64 KiB writes.
pub fn serve(
    stream: &mut TcpStream,
    path: &PathBuf,
    range: Option<&str>,
    head: bool,
) -> Result<(), String> {
    let mut file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(30)));
    let (status, start, end) = match range.map(|r| parse_range(r, len)) {
        Some(Some((s, e))) => (206, s, e),
        Some(None) => {
            let h = format!(
                "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{len}\r\nContent-Length: 0\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n"
            );
            return stream.write_all(h.as_bytes()).map_err(|e| e.to_string());
        }
        None => (200, 0, len.saturating_sub(1)),
    };
    let count = if len == 0 { 0 } else { end - start + 1 };
    let mut header = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: video/mp4\r\nContent-Length: {count}\r\nAccept-Ranges: bytes\r\nAccess-Control-Allow-Origin: *\r\nCache-Control: max-age=3600\r\nConnection: close\r\n",
        if status == 206 { "Partial Content" } else { "OK" }
    );
    if status == 206 {
        header.push_str(&format!("Content-Range: bytes {start}-{end}/{len}\r\n"));
    }
    header.push_str("\r\n");
    stream
        .write_all(header.as_bytes())
        .map_err(|e| e.to_string())?;
    if head || count == 0 {
        return Ok(());
    }
    file.seek(SeekFrom::Start(start))
        .map_err(|e| e.to_string())?;
    let mut left = count;
    let mut buf = vec![0u8; 64 * 1024];
    while left > 0 {
        let want = (left as usize).min(buf.len());
        let n = file.read(&mut buf[..want]).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        // A client that seeks or closes early ends the write; that is normal.
        if stream.write_all(&buf[..n]).is_err() {
            return Ok(());
        }
        left -= n as u64;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_ranges() {
        assert_eq!(parse_range("bytes=0-", 100), Some((0, 99)));
        assert_eq!(parse_range("bytes=10-19", 100), Some((10, 19)));
        assert_eq!(parse_range("bytes=90-200", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=-10", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=100-", 100), None);
        assert_eq!(parse_range("items=0-1", 100), None);
    }
}
