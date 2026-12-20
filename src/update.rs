//! Installs RustyMail for the user and updates it from GitHub releases, the way Rusty Teams
//! does (its ADR 0014): the copy in `~/.local/share/rustymail` replaces itself, no root needed.

use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

const REPO: &str = "JeremyvanWijngaarden/RustyMail";
/// The release asset `.github/workflows/release.yml` uploads.
const ASSET: &str = "rustymail-linux-amd64";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The window's app id; the desktop entry names it so docks pair the window with the entry.
pub const APP_ID: &str = "rustymail";

type Result<T> = std::result::Result<T, String>;

/// Where the running copy lives, which decides whether it installs or updates itself.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Place {
    /// The copy in our data folder: it updates itself.
    Installed,
    /// A cargo build or a package: it leaves installing and updating to its owner.
    #[default]
    Managed,
    /// A downloaded binary: it offers to install itself.
    Loose,
}

pub fn place() -> Place {
    let Ok(exe) = std::env::current_exe() else {
        return Place::Managed;
    };
    if installed_exe().and_then(|path| fs::canonicalize(path).map_err(|e| e.to_string()))
        == Ok(exe.clone())
    {
        return Place::Installed;
    }
    // A Flatpak runs from /app and an AppImage sets $APPIMAGE: both are updated by downloading anew.
    let managed = exe.starts_with("/usr")
        || exe.starts_with("/opt")
        || exe.starts_with("/app")
        || std::env::var_os("APPIMAGE").is_some()
        || exe.components().any(|part| part.as_os_str() == "target");
    if managed {
        Place::Managed
    } else {
        Place::Loose
    }
}

fn data_dir() -> Result<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".local/share")))
        .ok_or_else(|| "neither XDG_DATA_HOME nor HOME is set".into())
}

pub fn installed_exe() -> Result<PathBuf> {
    Ok(data_dir()?.join("rustymail/rustymail"))
}

/// Copies the running binary into the data folder and adds a menu entry with an icon.
pub fn install() -> Result<()> {
    let current = std::env::current_exe().map_err(|e| e.to_string())?;
    let bytes = fs::read(current).map_err(|e| e.to_string())?;
    replace_installed(&bytes)?;
    let data = data_dir()?;
    let exe = installed_exe()?;
    write(
        &data.join(format!("icons/hicolor/scalable/apps/{APP_ID}.svg")),
        ICON.as_bytes(),
    )?;
    write(
        &data.join(format!("applications/{APP_ID}.desktop")),
        desktop_entry(&exe).as_bytes(),
    )?;
    refresh_desktop_caches(&data);
    Ok(())
}

/// A stale `icon-theme.cache` hides an icon added to a subfolder, so the menu showed none.
/// Rebuilds the caches as Rusty Teams does; each tool is optional and skipped when missing.
fn refresh_desktop_caches(data: &Path) {
    let run = |program: &str, arguments: &[&std::ffi::OsStr]| {
        let _ = std::process::Command::new(program)
            .args(arguments)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    };
    run(
        "update-desktop-database",
        &[data.join("applications").as_os_str()],
    );
    run(
        "gtk-update-icon-cache",
        &[
            "-f".as_ref(),
            "-t".as_ref(),
            data.join("icons/hicolor").as_os_str(),
        ],
    );
}

/// Writes next to the binary, then renames over it: a running copy keeps its old file.
fn replace_installed(bytes: &[u8]) -> Result<()> {
    let exe = installed_exe()?;
    let staged = exe.with_extension("new");
    fs::create_dir_all(exe.parent().ok_or("no install folder")?).map_err(|e| e.to_string())?;
    fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o755)
        .open(&staged)
        .and_then(|mut file| file.write_all(bytes))
        .map_err(|e| e.to_string())?;
    fs::rename(&staged, &exe).map_err(|e| e.to_string())
}

fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    fs::create_dir_all(path.parent().ok_or("no folder")?).map_err(|e| e.to_string())?;
    fs::write(path, bytes).map_err(|e| e.to_string())
}

fn desktop_entry(exe: &Path) -> String {
    // The Exec key quotes its argument; inside quotes these four need a backslash.
    let mut quoted = String::new();
    for ch in exe.to_string_lossy().chars() {
        if matches!(ch, '"' | '`' | '$' | '\\') {
            quoted.push('\\');
        }
        quoted.push(ch);
    }
    format!(
        "[Desktop Entry]\nType=Application\nName=RustyMail\nGenericName=Mail\n\
         Comment=Native Outlook mail client\nExec=\"{quoted}\"\nIcon={APP_ID}\n\
         StartupWMClass={APP_ID}\nTerminal=false\nCategories=Network;Email;\nKeywords=Outlook;Mail;\n"
    )
}

pub const ICON: &str = include_str!("../assets/icon.svg");

#[derive(Debug, Clone, Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Debug, Clone, Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
    /// `sha256:<hex>`, which GitHub computes when the asset is uploaded.
    digest: Option<String>,
}

/// A newer release than the running one.
#[derive(Debug, Clone)]
pub struct Update {
    pub version: String,
    asset: Asset,
}

/// Asks GitHub for the latest release; `None` when the running copy is current.
pub fn check() -> Result<Option<Update>> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let body = ureq::get(&url)
        .header("User-Agent", "RustyMail")
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| e.to_string())?
        .body_mut()
        .read_to_string()
        .map_err(|e| e.to_string())?;
    let release: Release = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    let version = release.tag_name.trim_start_matches('v').to_owned();
    if !newer(&version, VERSION) {
        return Ok(None);
    }
    let asset = release
        .assets
        .into_iter()
        .find(|asset| asset.name == ASSET)
        .ok_or("the release has no Linux binary yet")?;
    Ok(Some(Update { version, asset }))
}

/// Downloads the update, checks it, and puts it in place of the installed binary.
pub fn download(update: &Update) -> Result<()> {
    let asset = &update.asset;
    let bytes = ureq::get(&asset.browser_download_url)
        .header("User-Agent", "RustyMail")
        .call()
        .map_err(|e| e.to_string())?
        .body_mut()
        .with_config()
        .limit(asset.size + 1)
        .read_to_vec()
        .map_err(|e| e.to_string())?;
    verify(&bytes, asset.size, asset.digest.as_deref())?;
    replace_installed(&bytes)
}

/// The download must be the file GitHub announced: same size, a Linux binary, same SHA-256.
fn verify(bytes: &[u8], size: u64, digest: Option<&str>) -> Result<()> {
    let expected = digest
        .and_then(|digest| digest.strip_prefix("sha256:"))
        .ok_or("GitHub gave no checksum for the download")?;
    if bytes.len() as u64 != size || !bytes.starts_with(b"\x7fELF") {
        return Err("the download is incomplete or not a Linux program".into());
    }
    let actual: String = Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if !actual.eq_ignore_ascii_case(expected) {
        return Err("the download's checksum does not match".into());
    }
    Ok(())
}

/// Compares dotted versions by number, so 0.10.0 is newer than 0.9.0.
fn newer(candidate: &str, running: &str) -> bool {
    let parse = |version: &str| -> Option<Vec<u64>> {
        version.split('.').map(|part| part.parse().ok()).collect()
    };
    match (parse(candidate), parse(running)) {
        (Some(candidate), Some(running)) => candidate > running,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions_by_number() {
        assert!(newer("0.10.0", "0.9.0"));
        assert!(newer("0.2.0", "0.1.0"));
        assert!(!newer("0.1.0", "0.1.0"));
        assert!(!newer("0.1.0", "0.2.0"));
        assert!(
            !newer("1.0.0-beta", "0.1.0"),
            "unparsable tags are never offered"
        );
    }

    #[test]
    fn verifies_downloads() {
        let bytes = b"\x7fELF rest";
        // sha256 of the bytes above.
        let digest: String = Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let good = format!("sha256:{digest}");
        assert!(verify(bytes, 9, Some(&good)).is_ok());
        assert!(verify(bytes, 9, None).is_err(), "no checksum, no update");
        assert!(verify(bytes, 10, Some(&good)).is_err(), "wrong size");
        assert!(verify(b"#!/bin/sh", 9, Some(&good)).is_err(), "not ELF");
        let bad = format!("sha256:{}", "0".repeat(64));
        assert!(verify(bytes, 9, Some(&bad)).is_err(), "wrong checksum");
    }

    #[test]
    fn quotes_the_desktop_exec() {
        let entry = desktop_entry(Path::new("/home/a b/$x/rustymail"));
        assert!(entry.contains("Exec=\"/home/a b/\\$x/rustymail\"\n"));
    }
}
