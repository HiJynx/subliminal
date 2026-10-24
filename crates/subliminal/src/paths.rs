//! Locations of user configuration: settings, key bindings, packages and session.

use std::path::{Path, PathBuf};

use directories::ProjectDirs;

pub struct Paths {
    pub config: PathBuf,
}

const USER_SETTINGS_TEMPLATE: &str = "// Your settings. These override the defaults; see \"Preferences: Settings\"\n// in the command palette for every available option.\n{\n}\n";

const USER_KEYMAP_TEMPLATE: &str = "// Your key bindings. These take precedence over the defaults.\n// Example:\n// [\n//     { \"keys\": [\"primary+shift+u\"], \"command\": \"upper_case\" }\n// ]\n[\n]\n";

impl Paths {
    pub fn new() -> Self {
        // SUBLIMINAL_CONFIG_DIR lets tests and portable installs use a custom location.
        let config = std::env::var_os("SUBLIMINAL_CONFIG_DIR")
            .map(PathBuf::from)
            .or_else(|| ProjectDirs::from("org", "Subliminal", "Subliminal").map(|d| d.config_dir().to_path_buf()))
            .unwrap_or_else(|| PathBuf::from(".subliminal"));
        let paths = Self { config };
        paths.ensure();
        paths
    }

    fn ensure(&self) {
        let _ = std::fs::create_dir_all(self.user_package());
        write_if_missing(&self.user_settings(), USER_SETTINGS_TEMPLATE);
        write_if_missing(&self.user_keymap(), USER_KEYMAP_TEMPLATE);
    }

    pub fn packages(&self) -> PathBuf {
        self.config.join("Packages")
    }

    pub fn user_package(&self) -> PathBuf {
        self.packages().join("User")
    }

    pub fn user_settings(&self) -> PathBuf {
        self.user_package().join("Preferences.json")
    }

    pub fn user_keymap(&self) -> PathBuf {
        self.user_package().join("Default.keymap.json")
    }

    pub fn session(&self) -> PathBuf {
        self.config.join("Session.json")
    }
}

fn write_if_missing(path: &Path, contents: &str) {
    if !path.exists() {
        let _ = std::fs::write(path, contents);
    }
}
