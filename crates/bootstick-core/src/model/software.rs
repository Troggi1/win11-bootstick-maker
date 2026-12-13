use std::path::PathBuf;

use serde::{Deserialize, Serialize};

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
    /// Alternative Windows Uninstall DisplayName aliases used when detecting installed apps.
    #[serde(default)]
    pub aliases: Vec<String>,
    /// Install folder passed as `winget install --location` for packages whose manifest has
    /// `InstallLocationRequired: true` (e.g. Battle.net). `%VAR%` environment variables are
    /// expanded on the target PC.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_location: Option<String>,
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

/// Parses one or more WinGet commands (e.g. pasted directly from `https://winget.run/` like
/// `winget install -e --id Discord.Discord;winget install -e --id Valve.Steam`) or plain
/// WinGet package IDs separated by `;`, `&&`, commas, or newlines.
pub fn parse_winget_input(input: &str) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    let normalized = input.replace("&&", ";").replace(['\r', '\n'], ";");

    for raw_segment in normalized.split(';') {
        let seg = raw_segment.trim();
        if seg.is_empty() {
            continue;
        }

        let tokens: Vec<&str> = seg.split_whitespace().collect();
        let mut extracted: Option<String> = None;

        // 1. Check for `--id <PKG>` or `-i <PKG>` (or `--id=<PKG>`)
        for (idx, tok) in tokens.iter().enumerate() {
            if tok.eq_ignore_ascii_case("--id") || tok.eq_ignore_ascii_case("-i") {
                if let Some(next) = tokens.get(idx + 1) {
                    let clean = next.trim_matches(|c| c == '"' || c == '\'' || c == ',');
                    if !clean.is_empty() && !clean.starts_with('-') {
                        extracted = Some(clean.to_string());
                        break;
                    }
                }
            } else if let Some(rest) = tok
                .strip_prefix("--id=")
                .or_else(|| tok.strip_prefix("--ID="))
            {
                let clean = rest.trim_matches(|c| c == '"' || c == '\'' || c == ',');
                if !clean.is_empty() {
                    extracted = Some(clean.to_string());
                    break;
                }
            }
        }

        // 2. Fallback: handle `winget install <PKG>` without `--id`, or bare IDs separated by commas/spaces
        if extracted.is_none() {
            let is_winget_cmd = tokens
                .first()
                .map(|t| t.eq_ignore_ascii_case("winget") || t.eq_ignore_ascii_case("winget.exe"))
                .unwrap_or(false);

            if is_winget_cmd {
                let mut skip_next = false;
                for tok in tokens.iter().skip(1) {
                    if skip_next {
                        skip_next = false;
                        continue;
                    }
                    if tok.eq_ignore_ascii_case("install") || tok.eq_ignore_ascii_case("add") {
                        continue;
                    }
                    if tok.starts_with('-') {
                        if matches!(
                            tok.to_ascii_lowercase().as_str(),
                            "-s" | "--source" | "-v" | "--version" | "--scope" | "-l" | "--location"
                        ) {
                            skip_next = true;
                        }
                        continue;
                    }
                    let clean = tok.trim_matches(|c| c == '"' || c == '\'' || c == ',');
                    if !clean.is_empty() {
                        extracted = Some(clean.to_string());
                        break;
                    }
                }
            } else {
                for part in seg.split([',', ' ', '\t']) {
                    let clean = part.trim_matches(|c| c == '"' || c == '\'');
                    if !clean.is_empty()
                        && !clean.starts_with('-')
                        && !ids.iter().any(|existing| existing.eq_ignore_ascii_case(clean))
                    {
                        ids.push(clean.to_string());
                    }
                }
                continue;
            }
        }

        if let Some(pkg) = extracted {
            if !ids.iter().any(|existing| existing.eq_ignore_ascii_case(&pkg)) {
                ids.push(pkg);
            }
        }
    }

    ids
}

pub fn friendly_name_from_winget_id(pkg_id: &str) -> String {
    let tail = pkg_id.rsplit('.').next().unwrap_or(pkg_id).trim();
    if tail.is_empty() {
        pkg_id.to_string()
    } else {
        tail.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_winget_run_semicolon_command_list() {
        let raw = "winget install -e --id Discord.Discord;winget install -e --id Valve.Steam";
        assert_eq!(
            parse_winget_input(raw),
            vec!["Discord.Discord".to_string(), "Valve.Steam".to_string()]
        );
    }

    #[test]
    fn parses_multiline_quoted_and_bare_winget_ids() {
        let raw = r#"
            winget install --exact --id "Obsidian.Obsidian" --source winget
            winget install -e --id=Mozilla.Firefox && winget install -e --id Discord.Discord
            7zip.7zip, VideoLAN.VLC
        "#;
        assert_eq!(
            parse_winget_input(raw),
            vec![
                "Obsidian.Obsidian".to_string(),
                "Mozilla.Firefox".to_string(),
                "Discord.Discord".to_string(),
                "7zip.7zip".to_string(),
                "VideoLAN.VLC".to_string(),
            ]
        );
    }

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
