//! Installs RustyMail for the user and updates it from GitHub releases, the way Rusty Teams
//! does (its ADR 0014): the copy in `~/.local/share/rustymail` replaces itself, no root needed.
//! An AppImage overwrites its own file; a Flatpak has the host's flatpak install the new bundle.

use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

const REPO: &str = "JeremyvanWijngaarden/RustyMail";
/// The release assets `.github/workflows/release.yml` uploads.
const ASSET: &str = "rustymail-linux-amd64";
const APPIMAGE_ASSET: &str = "rustymail-x86_64.AppImage";
const FLATPAK_ASSET: &str = "rustymail-x86_64.flatpak";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The window's app id; the desktop entry names it so docks pair the window with the entry.
pub const APP_ID: &str = "rustymail";

type Result<T> = std::result::Result<T, String>;

/// Where the running copy lives, which decides whether it installs or updates itself.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Place {
    /// The copy in our data folder, an AppImage or a Flatpak: it updates itself.
    Installed,
    /// A cargo build or a package: it leaves installing and updating to its owner.
    #[default]
    Managed,
    /// A downloaded binary: it offers to install itself.
    Loose,
}

/// How the running copy was shipped, which decides how it replaces itself.
enum Kind {
    Binary,
    AppImage(PathBuf),
    Flatpak,
}

fn kind() -> Kind {
    if crate::browser::in_flatpak() {
        Kind::Flatpak
    } else if let Some(path) = std::env::var_os("APPIMAGE") {
        Kind::AppImage(path.into())
    } else {
        Kind::Binary
    }
}

pub fn place() -> Place {
    if !matches!(kind(), Kind::Binary) {
        return Place::Installed;
    }
    let Ok(exe) = std::env::current_exe() else {
        return Place::Managed;
    };
    if installed_exe().and_then(|path| fs::canonicalize(path).map_err(|e| e.to_string()))
        == Ok(exe.clone())
    {
        return Place::Installed;
    }
    let managed = exe.starts_with("/usr")
        || exe.starts_with("/opt")
        || exe.components().any(|part| part.as_os_str() == "target");
    if managed {
        Place::Managed
    } else {
        Place::Loose
    }
}

pub fn data_dir() -> Result<PathBuf> {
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
    replace(&installed_exe()?, &bytes)?;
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

/// Writes next to the program, then renames over it: a running copy keeps its old file.
fn replace(exe: &Path, bytes: &[u8]) -> Result<()> {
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
    fs::rename(&staged, exe).map_err(|e| e.to_string())
}

/// The sandbox cannot change /app, so the host's flatpak reinstalls the app from the bundle, in
/// the installation the running copy came from. The running copy keeps its files until it exits.
fn install_flatpak(bytes: &[u8]) -> Result<()> {
    // The app's cache folder has the same path inside the sandbox and on the host.
    let cache = std::env::var_os("XDG_CACHE_HOME").ok_or("XDG_CACHE_HOME is not set")?;
    let bundle = Path::new(&cache).join("update.flatpak");
    write(&bundle, bytes)?;
    let info = fs::read_to_string("/.flatpak-info").map_err(|e| e.to_string())?;
    // shortcut: assumes the default per-user folder; a custom FLATPAK_USER_DIR is treated as system.
    let user = info
        .lines()
        .any(|line| line.starts_with("app-path=") && line.contains("/.local/share/flatpak/"));
    let output = std::process::Command::new("flatpak-spawn")
        .args([
            "--host",
            "flatpak",
            "install",
            "--reinstall",
            "-y",
            "--noninteractive",
        ])
        .arg(if user { "--user" } else { "--system" })
        .arg(&bundle)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| e.to_string());
    let _ = fs::remove_file(&bundle);
    let output = output?;
    if !output.status.success() {
        return Err(format!(
            "flatpak install: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}

/// Starts the updated copy; the caller exits after.
pub fn restart() -> Result<()> {
    let mut command = match kind() {
        Kind::Binary => std::process::Command::new(installed_exe()?),
        Kind::AppImage(path) => std::process::Command::new(path),
        // Started by the host, so it outlives this instance and runs the new deployment.
        Kind::Flatpak => {
            let id = std::env::var("FLATPAK_ID").map_err(|_| "FLATPAK_ID is not set")?;
            let mut command = std::process::Command::new("flatpak-spawn");
            command.args(["--host", "flatpak", "run", &id]);
            command
        }
    };
    command.spawn().map(drop).map_err(|e| e.to_string())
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
    let name = match kind() {
        Kind::Binary => ASSET,
        Kind::AppImage(_) => APPIMAGE_ASSET,
        Kind::Flatpak => FLATPAK_ASSET,
    };
    let asset = release
        .assets
        .into_iter()
        .find(|asset| asset.name == name)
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
    let kind = kind();
    // A Flatpak bundle is no program itself; the others must be ELF.
    let program = !matches!(kind, Kind::Flatpak);
    verify(&bytes, asset.size, asset.digest.as_deref(), program)?;
    match kind {
        Kind::Binary => replace(&installed_exe()?, &bytes),
        Kind::AppImage(path) => replace(&path, &bytes),
        Kind::Flatpak => install_flatpak(&bytes),
    }
}

/// The download must be the file GitHub announced: same size, a Linux binary when `program`,
/// same SHA-256.
fn verify(bytes: &[u8], size: u64, digest: Option<&str>, program: bool) -> Result<()> {
    let expected = digest
        .and_then(|digest| digest.strip_prefix("sha256:"))
        .ok_or("GitHub gave no checksum for the download")?;
    if bytes.len() as u64 != size || (program && !bytes.starts_with(b"\x7fELF")) {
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
        assert!(verify(bytes, 9, Some(&good), true).is_ok());
        assert!(
            verify(bytes, 9, None, true).is_err(),
            "no checksum, no update"
        );
        assert!(verify(bytes, 10, Some(&good), true).is_err(), "wrong size");
        assert!(
            verify(b"#!/bin/sh", 9, Some(&good), true).is_err(),
            "not ELF"
        );
        let bad = format!("sha256:{}", "0".repeat(64));
        assert!(
            verify(bytes, 9, Some(&bad), true).is_err(),
            "wrong checksum"
        );
        let script = b"not a program";
        let digest: String = Sha256::digest(script)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let good = format!("sha256:{digest}");
        assert!(
            verify(script, 13, Some(&good), false).is_ok(),
            "a bundle need not be ELF"
        );
    }

    #[test]
    fn quotes_the_desktop_exec() {
        let entry = desktop_entry(Path::new("/home/a b/$x/rustymail"));
        assert!(entry.contains("Exec=\"/home/a b/\\$x/rustymail\"\n"));
    }
}
