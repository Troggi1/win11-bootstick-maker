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

/// Reduces a (possibly user- or profile-supplied) file name to a safe bare file name:
/// no directories (no `..\` path traversal), no characters Windows forbids, never empty.
pub fn sanitize_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches(|c: char| c == '.' || c.is_whitespace());
    if trimmed.is_empty() {
        "installer.exe".to_string()
    } else {
        trimmed.to_string()
    }
}

/// File name for a downloaded installer: safe, and always ending in `.exe` or `.msi` so Windows
/// can actually execute it (URLs like `https://example.com/latest` have no extension).
pub fn download_file_name(name: &str) -> String {
    let safe = sanitize_file_name(name);
    let lower = safe.to_ascii_lowercase();
    if lower.ends_with(".exe") || lower.ends_with(".msi") {
        safe
    } else {
        format!("{safe}.exe")
    }
}

/// Makes every local installer's `staged_filename` safe and unique (case-insensitive), so two
/// installers both called `setup.exe` no longer overwrite each other on the stick.
pub fn make_staged_filenames_unique(items: &mut [CustomSoftwareItem]) {
    let mut taken: Vec<String> = Vec::new();
    for item in items.iter_mut() {
        let CustomSoftwareSource::LocalInstaller {
            staged_filename, ..
        } = &mut item.source
        else {
            continue;
        };
        let base = sanitize_file_name(staged_filename);
        let mut candidate = base.clone();
        let mut counter = 1;
        while taken.iter().any(|t| t.eq_ignore_ascii_case(&candidate)) {
            candidate = if counter == 1 {
                format!("{}_{base}", sanitize_file_name(&item.id))
            } else {
                format!("{}_{counter}_{base}", sanitize_file_name(&item.id))
            };
            counter += 1;
        }
        taken.push(candidate.clone());
        *staged_filename = candidate;
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn local(id: &str, staged: &str) -> CustomSoftwareItem {
        CustomSoftwareItem {
            id: id.into(),
            name: id.into(),
            source: CustomSoftwareSource::LocalInstaller {
                source_path: PathBuf::from(staged),
                staged_filename: staged.into(),
            },
            silent_args: String::new(),
            interactive_fallback: true,
        }
    }

    fn staged(item: &CustomSoftwareItem) -> &str {
        match &item.source {
            CustomSoftwareSource::LocalInstaller { staged_filename, .. } => staged_filename,
            _ => unreachable!(),
        }
    }

    #[test]
    fn sanitizes_paths_and_forbidden_characters() {
        assert_eq!(sanitize_file_name(r"..\..\Windows\evil.exe"), "evil.exe");
        assert_eq!(sanitize_file_name("dir/sub/setup.msi"), "setup.msi");
        assert_eq!(sanitize_file_name("a:b?c*.exe"), "a_b_c_.exe");
        assert_eq!(sanitize_file_name(" .. "), "installer.exe");
        assert_eq!(sanitize_file_name(""), "installer.exe");
    }

    #[test]
    fn download_names_always_get_an_executable_extension() {
        assert_eq!(download_file_name("latest"), "latest.exe");
        assert_eq!(download_file_name("Setup.MSI"), "Setup.MSI");
        assert_eq!(download_file_name("tool.exe"), "tool.exe");
        assert_eq!(download_file_name("../x/run.zip"), "run.zip.exe");
    }

    #[test]
    fn duplicate_installer_names_no_longer_overwrite_each_other() {
        let mut items = vec![
            local("custom_1", "setup.exe"),
            local("custom_2", "SETUP.exe"),
            local("custom_3", r"..\setup.exe"),
            local("custom_4", "other.msi"),
        ];
        make_staged_filenames_unique(&mut items);
        let names: Vec<&str> = items.iter().map(staged).collect();
        assert_eq!(names[0], "setup.exe");
        assert_eq!(names[1], "custom_2_SETUP.exe");
        assert_eq!(names[2], "custom_3_setup.exe");
        assert_eq!(names[3], "other.msi");
    }
}
