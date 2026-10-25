use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct Config {
    pub api_key: String,
    pub hotkey: String,
    #[serde(default = "default_translate_language")]
    pub translate_language: String,
    pub model: String,
    pub prompt: Prompt,
    #[serde(default)]
    pub vocabulary: Vec<String>,
    #[serde(default = "default_true")]
    pub jarvis_mode: bool,
}

fn default_translate_language() -> String {
    "繁體中文".to_string()
}

fn default_true() -> bool {
    true
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct Prompt {
    pub system: String,
}

impl Config {
    pub fn save(&self) -> anyhow::Result<()> {
        let path = config_path();
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let content = toml::to_string_pretty(self)?;
        fs::write(&path, &content)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        }
        Ok(())
    }

    pub fn load() -> anyhow::Result<Self> {
        let path = config_path();

        // Warn if config is world/group-readable (API key exposure risk)
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Ok(meta) = fs::metadata(&path) {
                if meta.permissions().mode() & 0o077 != 0 {
                    eprintln!(
                        "⚠️  警告：{} 權限過寬，請執行 chmod 600 {} 以保護 API key",
                        path.display(),
                        path.display()
                    );
                }
            }
        }

        let content = fs::read_to_string(&path).map_err(|_| {
            anyhow::anyhow!(
                "找不到設定檔：{}\n請複製 config.toml.example 並填入 API Key。",
                path.display()
            )
        })?;
        Ok(toml::from_str(&content)?)
    }
}

fn config_path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(home).join(".config/rtype/config.toml")
}
