//! Native desktop image picker through xdg-desktop-portal's FileChooser, so
//! the dialog is the desktop's own (Dolphin on Plasma, Nautilus on GNOME) and
//! egui needs no file dialog of its own.

use std::collections::HashMap;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result};
use futures_util::StreamExt;
use zbus::{Connection, OwnedVariant, Proxy, Variant};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
static TOKEN_SEQ: AtomicU64 = AtomicU64::new(1);

/// Blocks until the dialog closes. Returns `None` when cancelled.
pub fn pick_image(title: &str) -> Result<Option<PathBuf>> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(pick(title))
}

/// Where the portal will answer: it derives the Request object's path from
/// our bus name and the token, so listening there before asking means a fast
/// answer can't arrive ahead of the match rule.
fn request_path(conn: &Connection, token: &str) -> Result<String> {
    let sender = conn
        .unique_name()
        .context("no unique bus name")?
        .trim_start_matches(':')
        .replace('.', "_");
    Ok(format!(
        "/org/freedesktop/portal/desktop/request/{sender}/{token}"
    ))
}

/// Glob filter for PNG/JPEG images (type `0` = glob pattern, matching both
/// cases since portals look MIME types up by name).
fn image_filters() -> Vec<(&'static str, Vec<(u32, &'static str)>)> {
    vec![(
        "Images",
        vec![
            (0, "*.png"),
            (0, "*.PNG"),
            (0, "*.jpg"),
            (0, "*.JPG"),
            (0, "*.jpeg"),
            (0, "*.JPEG"),
        ],
    )]
}

async fn pick(title: &str) -> Result<Option<PathBuf>> {
    let conn = Connection::session().await?;
    let seq = TOKEN_SEQ.fetch_add(1, Ordering::Relaxed);
    let token = format!("vinoopeneffects_{}_{seq}", std::process::id());
    let request = Proxy::new(
        &conn,
        PORTAL,
        request_path(&conn, &token)?,
        "org.freedesktop.portal.Request",
    )
    .await?;
    let mut responses = request.receive_signal("Response").await?;
    let chooser = Proxy::new(
        &conn,
        PORTAL,
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.FileChooser",
    )
    .await?;
    let filters = image_filters();
    let options: HashMap<&str, Variant<'_>> = HashMap::from([
        ("handle_token", Variant::from(token.as_str())),
        ("modal", Variant::from(true)),
        ("filters", Variant::from(filters)),
    ]);
    let _: zbus::OwnedObjectPath = chooser
        .call("OpenFile", &("", title, options))
        .await
        .context("no desktop file chooser portal is available")?;
    let message = responses
        .next()
        .await
        .context("the file chooser portal closed unexpectedly")?;
    let (code, results): (u32, HashMap<String, OwnedVariant>) = message.body().deserialize()?;
    if code != 0 {
        return Ok(None);
    }
    let uri = match results.get("uris").map(|v| &**v) {
        Some(Variant::Array(a)) => a.iter().find_map(|v| match v {
            Variant::Str(s) => Some(s.to_string()),
            _ => None,
        }),
        _ => None,
    };
    Ok(uri.as_deref().and_then(file_uri_path))
}

/// `file:///a%20b` as `/a b`. Anything but a local file URI is `None`.
pub fn file_uri_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    Some(PathBuf::from(std::ffi::OsString::from_vec(percent_decode(
        rest.as_bytes(),
    ))))
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_decode(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_uris_decode_to_paths() {
        assert_eq!(
            file_uri_path("file:///home/u/My%20Background.png"),
            Some(PathBuf::from("/home/u/My Background.png"))
        );
        assert_eq!(
            file_uri_path("file://localhost/tmp/%C3%A9t%C3%A9.jpg"),
            Some(PathBuf::from("/tmp/été.jpg"))
        );
        assert_eq!(
            file_uri_path("file:///a/100%"),
            Some(PathBuf::from("/a/100%"))
        );
        assert_eq!(file_uri_path("https://example.com/x.png"), None);
        assert_eq!(file_uri_path("file://host/x.png"), None);
    }

    #[test]
    fn percent_not_followed_by_two_hex_digits_stays_as_written() {
        for uri_path in ["/a%+f", "/a%-1", "/a%2", "/a%zz", "/a%"] {
            assert_eq!(
                file_uri_path(&format!("file://{uri_path}")),
                Some(PathBuf::from(uri_path))
            );
        }
    }

    #[test]
    fn image_filters_cover_png_and_jpeg_in_both_cases() {
        let filters = image_filters();
        assert_eq!(filters.len(), 1);
        let (label, globs) = &filters[0];
        assert_eq!(*label, "Images");
        assert!(globs.iter().all(|(kind, _)| *kind == 0));
        let patterns: Vec<&str> = globs.iter().map(|(_, p)| *p).collect();
        assert!(patterns.contains(&"*.png"));
        assert!(patterns.contains(&"*.PNG"));
        assert!(patterns.contains(&"*.jpg"));
        assert!(patterns.contains(&"*.jpeg"));
    }
}
