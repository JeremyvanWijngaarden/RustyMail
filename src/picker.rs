//! The desktop's own file dialog, through the XDG portal: it also works inside a Flatpak.

use std::collections::HashMap;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use iced::futures::StreamExt;
use zbus::{OwnedVariant, Variant};

/// The files the user picks; none when they cancel.
pub async fn files(title: String) -> Result<Vec<PathBuf>, String> {
    static ASKED: AtomicU32 = AtomicU32::new(0);
    let failed = |error: zbus::Error| error.to_string();
    let connection = crate::background(crate::notify::connection)
        .await
        .ok_or("no D-Bus session")?;
    let sender = connection
        .unique_name()
        .ok_or("no D-Bus name")?
        .trim_start_matches(':')
        .replace('.', "_");
    let token = format!("rustymail{}", ASKED.fetch_add(1, Ordering::Relaxed));
    // The portal answers with a signal on this path: listen before asking, so it cannot be missed.
    let rule = format!(
        "type='signal',interface='org.freedesktop.portal.Request',member='Response',\
         path='/org/freedesktop/portal/desktop/request/{sender}/{token}'"
    );
    let mut answers = zbus::MessageStream::for_match_rule(rule.as_str(), connection, None)
        .await
        .map_err(failed)?;
    let options = HashMap::from([
        ("handle_token", Variant::from(token.as_str())),
        ("multiple", Variant::from(true)),
    ]);
    connection
        .call_method(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.FileChooser"),
            "OpenFile",
            &("", title.as_str(), options),
        )
        .await
        .map_err(failed)?;
    let answer = answers
        .next()
        .await
        .ok_or("the file dialog gave no answer")?
        .map_err(failed)?;
    let (code, mut results): (u32, HashMap<String, OwnedVariant>) =
        answer.body().deserialize().map_err(failed)?;
    if code != 0 {
        return Ok(Vec::new()); // cancelled
    }
    let uris = results
        .remove("uris")
        .and_then(|uris| Vec::<String>::try_from(uris).ok())
        .unwrap_or_default();
    Ok(uris.iter().filter_map(|uri| path(uri)).collect())
}

/// "file:///home/a/mijn%20rapport.pdf" → its path.
fn path(uri: &str) -> Option<PathBuf> {
    let mut rest = uri.strip_prefix("file://")?.bytes();
    let mut bytes = Vec::new();
    while let Some(byte) = rest.next() {
        bytes.push(if byte == b'%' {
            let hex = [rest.next()?, rest.next()?];
            u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?
        } else {
            byte
        });
    }
    Some(std::ffi::OsString::from_vec(bytes).into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_file_uris() {
        let path = super::path("file:///home/a/mijn%20rapport%C3%A9.pdf").unwrap();
        assert_eq!(path.to_str(), Some("/home/a/mijn rapporté.pdf"));
        assert!(super::path("https://example.com/x").is_none());
    }
}
