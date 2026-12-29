use serde::{Deserialize, Serialize};
use chrono::{DateTime, Utc};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub adb_path: Option<String>,
    pub bookmarks: Vec<Bookmark>,
    pub target_presets: Vec<TargetPreset>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Bookmark {
    pub name: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TargetPreset {
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DeviceState {
    Device,
    Unauthorized,
    Offline,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AndroidDevice {
    pub serial: String,
    pub model: String,
    pub state: DeviceState,
    pub battery_percent: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageVolume {
    pub id: String, // e.g., "emulated" or "0000-0097"
    pub name: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct LocalFile {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: DateTime<Utc>,
    pub extension: Option<String>,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct RemoteFile {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: DateTime<Utc>,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum TransferStatus {
    Pending,
    Transferring {
        current_file: String,
        progress: f32,
        speed_mbps: f64,
        eta_secs: u64,
    },
    Verifying,
    Completed,
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct TransferTask {
    pub id: u64,
    pub source_path: PathBuf,
    pub target_path: String,
    pub status: TransferStatus,
}
