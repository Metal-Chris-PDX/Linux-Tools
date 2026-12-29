use anyhow::{anyhow, Result};
use crate::models::{AndroidDevice, DeviceState, RemoteFile, StorageVolume};
use regex::Regex;
use std::path::Path;
use std::process::Command;

pub struct AdbClient {
    adb_path: String,
}

impl AdbClient {
    pub fn new(adb_path: Option<String>) -> Result<Self> {
        let path = match adb_path {
            Some(p) if !p.trim().is_empty() => p,
            _ => "adb".to_string(),
        };
        Ok(Self { adb_path: path })
    }

    pub fn run(&self, args: &[&str]) -> Result<String> {
        let output = Command::new(&self.adb_path).args(args).output()?;
        if !output.status.success() {
            return Err(anyhow!(
                "ADB failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    }

    pub async fn get_devices(&self) -> Result<Vec<AndroidDevice>> {
        let output = self.run(&["devices", "-l"])?;
        let mut devices = Vec::new();
        let re = Regex::new(r"(?P<serial>\S+)\s+(?P<state>\S+)(?:.*?model:(?P<model>\S+))?")?;

        for line in output.lines().skip(1) {
            if let Some(caps) = re.captures(line) {
                let serial = caps["serial"].to_string();
                let state = match &caps["state"] {
                    "device" => DeviceState::Device,
                    "unauthorized" => DeviceState::Unauthorized,
                    "offline" => DeviceState::Offline,
                    _ => DeviceState::Unknown,
                };
                let model = caps
                    .name("model")
                    .map(|m| m.as_str().replace('_', " "))
                    .unwrap_or_else(|| "Android Device".to_string());

                let battery_percent = if state == DeviceState::Device {
                    self.get_battery(&serial).await.unwrap_or(None)
                } else {
                    None
                };

                devices.push(AndroidDevice {
                    serial,
                    model,
                    state,
                    battery_percent,
                });
            }
        }
        Ok(devices)
    }

    pub async fn get_battery(&self, serial: &str) -> Result<Option<u8>> {
        let output = self.run(&["-s", serial, "shell", "dumpsys", "battery"])?;
        let re = Regex::new(r"level:\s*(\d+)")?;
        Ok(re.captures(&output).and_then(|c| c[1].parse().ok()))
    }

    pub async fn get_storage_volumes(&self, serial: &str) -> Result<Vec<StorageVolume>> {
        let output = self.run(&["-s", serial, "shell", "ls", "/storage/"])?;
        let mut volumes = vec![StorageVolume {
            id: "emulated".to_string(),
            name: "Internal Storage".to_string(),
            total_bytes: 0,
            free_bytes: 0,
        }];

        for line in output.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty()
                && trimmed != "emulated"
                && trimmed != "self"
                && trimmed != "sdcard0"
            {
                volumes.push(StorageVolume {
                    id: trimmed.to_string(),
                    name: format!("SD Card ({})", trimmed),
                    total_bytes: 0,
                    free_bytes: 0,
                });
            }
        }

        for vol in volumes.iter_mut() {
            let path = if vol.id == "emulated" {
                "/storage/emulated/0".to_string()
            } else {
                format!("/storage/{}", vol.id)
            };
            if let Ok(df_output) = self.run(&["-s", serial, "shell", "df", "-k", &path]) {
                if let Some(last_line) = df_output.lines().last() {
                    let parts: Vec<&str> = last_line.split_whitespace().collect();
                    if parts.len() >= 4 {
                        vol.total_bytes = parts[1].parse::<u64>().unwrap_or(0) * 1024;
                        vol.free_bytes = parts[3].parse::<u64>().unwrap_or(0) * 1024;
                    }
                }
            }
        }

        Ok(volumes)
    }

    pub async fn list_remote_dir(&self, serial: &str, path: &str) -> Result<Vec<RemoteFile>> {
        let escaped = format!("\"{}\"", path.replace('"', "\\\""));
        let output = self.run(&["-s", serial, "shell", "ls", "-la", &escaped])?;
        let mut files = Vec::new();
        let now = chrono::Utc::now();
        let re = Regex::new(
            r"^(?P<type>[-dl])(?P<perms>[rwxstST-]+)\s+\d+\s+\S+\s+\S+\s+(?P<size>\d+)\s+(?P<date>\d{4}-\d{2}-\d{2}\s\d{2}:\d{2})\s+(?P<name>.+)$",
        )?;

        for line in output.lines() {
            if let Some(caps) = re.captures(line) {
                let name = caps["name"].trim().to_string();
                if name == "." || name == ".." {
                    continue;
                }
                let is_dir = &caps["type"] == "d" || &caps["type"] == "l";
                let size = caps["size"].parse::<u64>().unwrap_or(0);
                let clean_base = path.trim_end_matches('/');

                files.push(RemoteFile {
                    path: format!("{}/{}", clean_base, name),
                    name,
                    is_dir,
                    size,
                    modified: now,
                });
            }
        }

        files.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        Ok(files)
    }

    pub async fn push(&self, serial: &str, local_path: &Path, remote_dir: &str) -> Result<String> {
        let local_str = local_path.to_string_lossy().to_string();
        let clean_remote = format!("{}/", remote_dir.trim_end_matches('/'));
        self.run(&["-s", serial, "push", &local_str, &clean_remote])
    }

    pub async fn install_apk(&self, serial: &str, apk_path: &Path) -> Result<String> {
        let apk_str = apk_path.to_string_lossy().to_string();
        self.run(&["-s", serial, "install", "-r", "-g", &apk_str])
    }

    pub async fn mkdir(&self, serial: &str, path: &str) -> Result<()> {
        let escaped = format!("\"{}\"", path.replace('"', "\\\""));
        self.run(&["-s", serial, "shell", "mkdir", "-p", &escaped])?;
        Ok(())
    }

    pub async fn rm_rf(&self, serial: &str, path: &str) -> Result<()> {
        let escaped = format!("\"{}\"", path.replace('"', "\\\""));
        self.run(&["-s", serial, "shell", "rm", "-rf", &escaped])?;
        Ok(())
    }

    pub async fn trigger_media_scan(&self, serial: &str, path: &str) -> Result<()> {
        let uri = format!("\"file://{}\"", path.replace('"', "\\\""));
        let _ = self.run(&[
            "-s",
            serial,
            "shell",
            "am",
            "broadcast",
            "-a",
            "android.intent.action.MEDIA_SCANNER_SCAN_FILE",
            "-d",
            &uri,
        ]);
        Ok(())
    }
}
