use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};

// Shortcuts are fixed to the Fn family. A legacy `hotkey` key in old
// config files is ignored on load and dropped on the next save.
#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct Config {
    pub api_key: String,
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

#[cfg(test)]
mod tests {
    use super::*;

    const LEGACY: &str = r#"
api_key = "k"
hotkey = "Fn"
model = "gemini-test"

[prompt]
system = "s"
"#;

    #[test]
    fn legacy_config_without_translate_language_uses_default() {
        let cfg: Config = toml::from_str(LEGACY).unwrap();
        assert_eq!(cfg.translate_language, "繁體中文");
        assert!(cfg.vocabulary.is_empty());
        assert!(cfg.jarvis_mode);
    }

    #[test]
    fn explicit_translate_language_is_kept() {
        let toml = LEGACY.replace(
            "model = \"gemini-test\"",
            "model = \"gemini-test\"\ntranslate_language = \"English\"",
        );
        let cfg: Config = toml::from_str(&toml).unwrap();
        assert_eq!(cfg.translate_language, "English");
    }

    #[test]
    fn saved_config_round_trips() {
        let cfg: Config = toml::from_str(LEGACY).unwrap();
        let again: Config = toml::from_str(&toml::to_string_pretty(&cfg).unwrap()).unwrap();
        assert_eq!(again.translate_language, cfg.translate_language);
    }

    #[test]
    fn legacy_custom_hotkey_still_loads() {
        for key in ["RightCtrl", "RightCmd", "RightAlt", "F5", "F12", "Unknown"] {
            let toml = LEGACY.replace("hotkey = \"Fn\"", &format!("hotkey = \"{key}\""));
            let cfg: Config = toml::from_str(&toml).unwrap();
            assert_eq!(cfg.model, "gemini-test");
        }
    }

    #[test]
    fn saved_config_drops_legacy_hotkey() {
        let cfg: Config = toml::from_str(&LEGACY.replace("\"Fn\"", "\"RightCtrl\"")).unwrap();
        assert!(!toml::to_string_pretty(&cfg).unwrap().contains("hotkey"));
    }
}
