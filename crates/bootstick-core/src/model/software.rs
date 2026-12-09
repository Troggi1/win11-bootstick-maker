use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::model::os::OsApplicability;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SoftwareCatalogItem {
    pub id: String,
    pub name: String,
    pub winget_id: String,
    pub category: String,
    pub description: String,
    pub recommended: bool,
    #[serde(default)]
    pub presets: Vec<String>,
    #[serde(default)]
    pub hardware_tags: Vec<String>,
    /// Optional WinGet source (e.g. "msstore" for Store-only apps like WhatsApp).
    #[serde(default)]
    pub source: Option<String>,
    /// True for installers (like Spotify) that refuse to run with Administrator privileges.
    #[serde(default)]
    pub requires_non_elevated: bool,
    pub os: OsApplicability,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CustomSoftwareSource {
    /// Install via WinGet using a custom package ID (e.g. `Obsidian.Obsidian`).
    WingetId { package_id: String },
    /// Local .exe or .msi copied onto the USB stick under `\bootstick\installers\`.
    LocalInstaller {
        /// Path on the creator PC (used during USB build).
        source_path: PathBuf,
        /// Relative filename inside `\bootstick\installers\` on the USB stick.
        staged_filename: String,
    },
    /// Download from a direct HTTPS URL during post-install.
    DirectUrl {
        url: String,
        filename: String,
        sha256: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomSoftwareItem {
    pub id: String,
    pub name: String,
    pub source: CustomSoftwareSource,
    /// Optional silent arguments (e.g. `/S`, `/VERYSILENT`, `/qn /norestart`).
    pub silent_args: String,
    /// If true and silent args are empty (or silent fails), launch interactively.
    pub interactive_fallback: bool,
}

impl CustomSoftwareItem {
    pub fn source_label(&self) -> String {
        match &self.source {
            CustomSoftwareSource::WingetId { package_id } => format!("WinGet: {}", package_id),
            CustomSoftwareSource::LocalInstaller { staged_filename, .. } => {
                format!("Local Installer: {}", staged_filename)
            }
            CustomSoftwareSource::DirectUrl { url, .. } => format!("URL: {}", url),
        }
    }
}
