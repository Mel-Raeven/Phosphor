use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Default, Clone)]
pub struct Config {
    pub theme: Option<String>,
    pub model: Option<String>,
    /// last permission mode (only default / acceptEdits / auto are restored)
    pub mode: Option<String>,
    pub sidebar: Option<bool>,
    pub follow_system: Option<bool>,
    pub dark_theme: Option<String>,
    pub light_theme: Option<String>,
    /// folders opened through the project picker, most recent first
    pub projects: Option<Vec<String>>,
}

fn path() -> Option<std::path::PathBuf> {
    Some(dirs::config_dir()?.join("phosphor").join("config.json"))
}

impl Config {
    pub fn load() -> Self {
        path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        if let Some(p) = path() {
            if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Ok(s) = serde_json::to_string_pretty(self) {
                let _ = std::fs::write(p, s);
            }
        }
    }
}
