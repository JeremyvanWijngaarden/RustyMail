//! The user's choices, kept outside the cache so clearing it leaves them alone.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// A desktop notification for new unread mail in the inbox.
    pub notifications: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            notifications: true,
        }
    }
}

fn file() -> Option<std::path::PathBuf> {
    Some(
        crate::update::data_dir()
            .ok()?
            .join("rustymail/settings.json"),
    )
}

pub fn load() -> Settings {
    crate::cache::load(file()).unwrap_or_default()
}

pub fn save(settings: &Settings) {
    crate::cache::save(file(), settings);
}
