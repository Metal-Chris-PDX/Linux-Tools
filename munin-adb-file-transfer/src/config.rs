use anyhow::Result;
use crate::models::{Bookmark, Config, TargetPreset};
use std::path::PathBuf;

pub fn get_config_path() -> PathBuf {
    let mut path = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    path.push("munin-adb-file-transfer");
    path
}

pub fn load_config() -> Config {
    let path = get_config_path();
    let mut config = if let Ok(content) = std::fs::read_to_string(path.join("config.toml")) {
        toml::from_str(&content).unwrap_or_else(|_| default_config())
    } else {
        let cfg = default_config();
        let _ = save_config(&cfg);
        cfg
    };

    // Dynamically detect mounted network/external drives (/mnt, /media, /Volumes) without hardcoding
    for base in ["/mnt", "/media", "/Volumes"] {
        if let Ok(entries) = std::fs::read_dir(base) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() && !config.bookmarks.iter().any(|b| b.path == p) {
                    let name = entry.file_name().to_string_lossy().to_string();
                    config.bookmarks.push(Bookmark { name, path: p });
                }
            }
        }
    }

    config
}

fn default_config() -> Config {
    Config {
        adb_path: None,
        bookmarks: vec![
            Bookmark { name: "Home".to_string(), path: dirs::home_dir().unwrap_or_else(|| PathBuf::from("/")) },
            Bookmark { name: "Downloads".to_string(), path: dirs::download_dir().unwrap_or_else(|| PathBuf::from("/")) },
            Bookmark { name: "Documents".to_string(), path: dirs::document_dir().unwrap_or_else(|| PathBuf::from("/")) },
        ],
        target_presets: vec![
            TargetPreset { name: "Downloads".to_string(), path: "/sdcard/Download".to_string() },
            TargetPreset { name: "Games".to_string(), path: "/sdcard/Games".to_string() },
        ],
    }
}

pub fn save_config(config: &Config) -> Result<()> {
    let path = get_config_path();
    std::fs::create_dir_all(&path)?;
    let content = toml::to_string(config)?;
    std::fs::write(path.join("config.toml"), content)?;
    Ok(())
}
