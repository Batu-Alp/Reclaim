//! User settings, stored as a JSON file on this computer.

use std::path::{Path, PathBuf};
use std::{fs, io};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

const FILE_NAME: &str = "settings.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Language {
    En,
    Tr,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// `None` until the user picks one, which means the Windows language.
    pub language: Option<Language>,
    pub theme: Theme,
    pub snow: bool,
    /// Folders that scans leave out.
    pub excluded: Vec<String>,
}

impl Settings {
    /// A missing or damaged file gives the defaults, so the app always starts.
    pub fn load(folder: &Path) -> Self {
        fs::read(folder.join(FILE_NAME))
            .ok()
            .and_then(|json| serde_json::from_slice(&json).ok())
            .unwrap_or_default()
    }

    /// Replaces the file in one step, so a crash cannot leave half of it.
    pub fn save(&self, folder: &Path) -> io::Result<()> {
        fs::create_dir_all(folder)?;
        let temporary = folder.join(format!("{FILE_NAME}.tmp"));
        fs::write(&temporary, serde_json::to_vec_pretty(self)?)?;
        fs::rename(temporary, folder.join(FILE_NAME))
    }

    /// Applies the theme to the window itself, including the title bar.
    pub fn apply(&self, app: &AppHandle) {
        app.set_theme(match self.theme {
            Theme::System => None,
            Theme::Light => Some(tauri::Theme::Light),
            Theme::Dark => Some(tauri::Theme::Dark),
        });
    }
}

pub fn folder(app: &AppHandle) -> tauri::Result<PathBuf> {
    app.path().app_config_dir()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn settings_survive_a_restart() {
        let dir = TempDir::new().unwrap();
        let folder = dir.path().join("created on demand");
        let settings = Settings {
            language: Some(Language::Tr),
            theme: Theme::Dark,
            snow: true,
            excluded: vec![r"C:\Çok özel".into()],
        };
        Settings::default().save(&folder).unwrap();
        settings.save(&folder).unwrap();
        assert_eq!(Settings::load(&folder), settings);
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
    }

    #[test]
    fn missing_damaged_or_partial_files_fall_back_to_defaults() {
        let dir = TempDir::new().unwrap();
        assert_eq!(Settings::load(dir.path()), Settings::default());
        let write = |json: &str| fs::write(dir.path().join(FILE_NAME), json).unwrap();
        write("{ not json");
        assert_eq!(Settings::load(dir.path()), Settings::default());
        write(r#"{ "theme": "light", "fromANewerVersion": 1 }"#);
        let loaded = Settings::load(dir.path());
        assert_eq!((loaded.language, loaded.theme), (None, Theme::Light));
        assert!(!loaded.snow && loaded.excluded.is_empty());
    }
}
