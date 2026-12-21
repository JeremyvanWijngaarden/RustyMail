//! The last known folders and message lists, so they show at once while Outlook is still asked.
//! As in Rusty Teams' store: plain files only the user can read (0600 in a 0700 folder), no tokens.
//! Best effort: a missing or unreadable cache is an empty one.

use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::PathBuf;

use serde::Serialize;
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};

use crate::outlook::{Folder, Mail};

/// Enough to fill the list a few screens deep; more pages come in by scrolling.
const KEEP: usize = 200;

fn dir() -> Option<PathBuf> {
    Some(crate::update::data_dir().ok()?.join("rustymail/cache"))
}

/// Folder ids hold characters a file name cannot, so the file is named by their hash.
fn mails_file(folder_id: &str) -> Option<PathBuf> {
    let hash: String = Sha256::digest(folder_id.as_bytes())[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Some(dir()?.join(format!("mails-{hash}.json")))
}

pub(crate) fn load<T: DeserializeOwned>(path: Option<PathBuf>) -> Option<T> {
    serde_json::from_slice(&fs::read(path?).ok()?).ok()
}

pub(crate) fn save<T: Serialize + ?Sized>(path: Option<PathBuf>, value: &T) {
    let (Some(path), Ok(bytes)) = (path, serde_json::to_vec(value)) else {
        return;
    };
    let Some(dir) = path.parent() else {
        return;
    };
    let staged = path.with_extension("new");
    // Written aside, then renamed: a crash mid-write leaves the old cache, not half a file.
    let _ = fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .and_then(|()| {
            fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&staged)
        })
        .and_then(|mut file| file.write_all(&bytes))
        .and_then(|()| fs::rename(&staged, &path));
}

/// Removes everything cached; the next load and refresh fill it again.
pub fn clear() -> std::io::Result<()> {
    match dir().map(fs::remove_dir_all) {
        Some(Err(error)) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// When the newest inbox message already notified about arrived, as Outlook writes it, so a
/// restart notifies only what came in since.
pub fn seen() -> Option<String> {
    load(dir().map(|dir| dir.join("seen.json")))
}

pub fn save_seen(received: &str) {
    save(dir().map(|dir| dir.join("seen.json")), received);
}

/// How many bytes the cache takes on disk.
pub fn size() -> u64 {
    dir()
        .and_then(|dir| fs::read_dir(dir).ok())
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.metadata().ok())
        .map(|meta| meta.len())
        .sum()
}

pub fn folders() -> Vec<Folder> {
    load(dir().map(|dir| dir.join("folders.json"))).unwrap_or_default()
}

pub fn save_folders(folders: &[Folder]) {
    save(dir().map(|dir| dir.join("folders.json")), folders);
}

pub fn mails(folder_id: &str) -> Vec<Mail> {
    load(mails_file(folder_id)).unwrap_or_default()
}

pub fn save_mails(folder_id: &str, mails: &[Mail]) {
    save(mails_file(folder_id), &mails[..mails.len().min(KEEP)]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cached_list_reads_back_as_outlook_sent_it() {
        let mail: Mail = serde_json::from_value(serde_json::json!({
            "Id": "AAMk=", "Subject": "Hoi", "IsRead": true, "ReceivedDateTime": "2026-12-20T10:00:00Z",
            "From": {"EmailAddress": {"Name": "Ann", "Address": "ann@example.com"}},
            "Flag": {"FlagStatus": "Flagged"}
        }))
        .unwrap();
        let json = serde_json::to_value([&mail]).unwrap();
        let back: Vec<Mail> = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(serde_json::to_value(&back).unwrap(), json);

        let mut folder: Folder =
            serde_json::from_value(serde_json::json!({"Id": "f", "DisplayName": "Sub"})).unwrap();
        folder.depth = 2;
        let back: Folder = serde_json::from_value(serde_json::to_value(&folder).unwrap()).unwrap();
        assert_eq!(back.depth, 2, "the nesting survives the cache");
    }
}
