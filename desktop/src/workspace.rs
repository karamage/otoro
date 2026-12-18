use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DesktopConfig {
    pub last_workspace: Option<String>,
    #[serde(default)]
    pub recent_workspaces: Vec<String>,
}

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn default_demo_dir() -> PathBuf {
    home_dir().join(".otoro").join("demo")
}

pub fn config_path() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        home_dir()
            .join("Library")
            .join("Application Support")
            .join("Otoro")
            .join("config.json")
    }
    #[cfg(not(target_os = "macos"))]
    {
        home_dir().join(".otoro").join("desktop-config.json")
    }
}

impl DesktopConfig {
    pub fn load() -> Self {
        let path = config_path();
        fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let path = config_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(path, json);
        }
    }

    pub fn record_workspace(&mut self, dir: &Path) {
        let s = dir.to_string_lossy().to_string();
        self.last_workspace = Some(s.clone());
        self.recent_workspaces.retain(|x| x != &s);
        self.recent_workspaces.insert(0, s);
        self.recent_workspaces.truncate(8);
        self.save();
    }

    pub fn valid_recent(&self) -> Vec<String> {
        self.recent_workspaces
            .iter()
            .filter(|p| has_workspace_db(Path::new(p)))
            .cloned()
            .collect()
    }
}

pub fn has_workspace_db(dir: &Path) -> bool {
    dir.join("otoro.db").is_file()
}

/// If the user picks a repository or project folder that contains `.otoro/otoro.db`,
/// prefer that `.otoro` workspace directory automatically.
pub fn resolve_existing_workspace(dir: &Path) -> PathBuf {
    if has_workspace_db(dir) {
        return dir.to_path_buf();
    }
    let nested = dir.join(".otoro");
    if has_workspace_db(&nested) {
        return nested;
    }
    dir.to_path_buf()
}
