//! Software catalog items, custom software sources, safe installer filename helpers, and
//! quote-aware WinGet command parsing.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Entry in the built-in or overridden `software.json` WinGet app catalog.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SoftwareCatalogItem {
    pub id: String,
    pub name: String,
    /// Empty for apps with a `download_page`.
    #[serde(default)]
    pub winget_id: String,
    pub category: String,
    pub description: String,
    #[serde(default)]
    pub hardware_tags: Vec<String>,
    /// Optional WinGet source (e.g. `"msstore"` for Store-only apps like WhatsApp).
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
    /// Official page for apps that cannot be installed automatically; opened from "Next Steps".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_page: Option<String>,
    /// Passed as `winget install --installer-type`, for packages whose first choice is a plain ZIP
    /// without a Start menu entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installer_type: Option<String>,
    /// Names in the Start menu, best one first, if they differ from `name`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shortcut_names: Vec<String>,
    /// What the user still has to do in this app after the setup (shown under "Next Steps").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_step: Option<String>,
    /// Title of that step; without one it is "Open <name> once".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_step_title: Option<String>,
    /// Process name of an app that opens itself after the installation. It is closed again, so
    /// nothing pops up during the setup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opens_itself: Option<String>,
}

/// Origin of a user-added [`CustomSoftwareItem`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CustomSoftwareSource {
    /// Install via WinGet using a custom package ID (e.g. `Obsidian.Obsidian`).
    WingetId { package_id: String },
    /// Local `.exe` or `.msi` copied onto the USB stick under `\bootstick\installers\`.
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

/// A user-defined software package installed during post-install alongside catalog apps.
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
    /// Short display label describing the software source for the UI.
    pub fn source_label(&self) -> String {
        match &self.source {
            CustomSoftwareSource::WingetId { package_id } => format!("WinGet: {package_id}"),
            CustomSoftwareSource::LocalInstaller {
                staged_filename, ..
            } => format!("Local Installer: {staged_filename}"),
            CustomSoftwareSource::DirectUrl { url, .. } => format!("URL: {url}"),
        }
    }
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
        "installer.exe".into()
    } else {
        trimmed.into()
    }
}

/// File name for a downloaded installer: safe, and always ending in `.exe` or `.msi` so Windows
/// can actually execute it (URLs like `https://example.com/latest` have no extension).
pub fn download_file_name(name: &str) -> String {
    let safe = sanitize_file_name(name);
    if safe.to_ascii_lowercase().ends_with(".exe") || safe.to_ascii_lowercase().ends_with(".msi") {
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
        let (base, id) = (
            sanitize_file_name(staged_filename),
            sanitize_file_name(&item.id),
        );
        let (mut cand, mut n) = (base.clone(), 1u32);
        while taken.iter().any(|t| t.eq_ignore_ascii_case(&cand)) {
            cand = if n == 1 {
                format!("{id}_{base}")
            } else {
                format!("{id}_{n}_{base}")
            };
            n += 1;
        }
        taken.push(cand.clone());
        *staged_filename = cand;
    }
}

/// Splits a command segment into whitespace-delimited tokens while respecting single and double
/// quotes so paths with spaces (e.g. `--location "C:\Program Files\My App"`) stay intact.
fn split_quoted_tokens(seg: &str) -> Vec<String> {
    let (mut tokens, mut cur, mut quote) = (Vec::new(), String::new(), None::<char>);
    for ch in seg.chars() {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else {
                cur.push(ch);
            }
        } else if ch == '"' || ch == '\'' {
            quote = Some(ch);
        } else if ch.is_whitespace() {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

/// Parses one or more WinGet commands (e.g. pasted directly from `https://winget.run/` like
/// `winget install -e --id Discord.Discord;winget install -e --id Valve.Steam`) or plain
/// WinGet package IDs separated by `;`, `&&`, commas, or newlines.
///
/// Uses quote-aware tokenization so quoted paths with spaces (e.g. `--location "C:\Program Files\My App"`)
/// are not split into false package IDs, and handles `--id`/`-i` flags case-insensitively.
pub fn parse_winget_input(input: &str) -> Vec<String> {
    let clean = |t: &str| {
        let c = t.trim_matches(|c| c == '"' || c == '\'' || c == ',');
        (!c.is_empty() && !c.starts_with('-')).then(|| c.to_string())
    };
    let mut ids: Vec<String> = Vec::new();
    let mut push = |pkg: String| {
        if !ids.iter().any(|e| e.eq_ignore_ascii_case(&pkg)) {
            ids.push(pkg);
        }
    };

    for seg in input
        .replace("&&", ";")
        .replace(['\r', '\n'], ";")
        .split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let tokens = split_quoted_tokens(seg);
        // 1. Check for `--id <PKG>`, `-i <PKG>`, `--id=<PKG>`, or `-i=<PKG>` (case-insensitive).
        let from_flag = tokens.iter().enumerate().find_map(|(i, tok)| {
            if tok.eq_ignore_ascii_case("--id") || tok.eq_ignore_ascii_case("-i") {
                tokens.get(i + 1).and_then(|t| clean(t))
            } else {
                tok.split_once('=')
                    .filter(|(f, _)| f.eq_ignore_ascii_case("--id") || f.eq_ignore_ascii_case("-i"))
                    .and_then(|(_, v)| clean(v))
            }
        });
        // 2. Fallback: handle `winget install <PKG>` without `--id`, or bare IDs separated by commas/spaces.
        if let Some(pkg) = from_flag {
            push(pkg);
        } else if tokens.first().is_some_and(|t| {
            t.eq_ignore_ascii_case("winget") || t.eq_ignore_ascii_case("winget.exe")
        }) {
            let mut skip_next = false;
            for tok in tokens.iter().skip(1) {
                if std::mem::take(&mut skip_next)
                    || tok.eq_ignore_ascii_case("install")
                    || tok.eq_ignore_ascii_case("add")
                {
                    continue;
                }
                if tok.starts_with('-') {
                    skip_next = matches!(
                        tok.to_ascii_lowercase().as_str(),
                        "-s" | "--source" | "-v" | "--version" | "--scope" | "-l" | "--location"
                    );
                    continue;
                }
                if let Some(pkg) = clean(tok) {
                    push(pkg);
                    break;
                }
            }
        } else {
            for part in seg.split([',', ' ', '\t']) {
                if let Some(pkg) = clean(part) {
                    push(pkg);
                }
            }
        }
    }
    ids
}

/// Derives a short display name from the trailing segment of a dotted WinGet ID (e.g. `Valve.Steam` -> `Steam`).
pub fn friendly_name_from_winget_id(pkg_id: &str) -> String {
    let tail = pkg_id.rsplit('.').next().unwrap_or(pkg_id).trim();
    if tail.is_empty() {
        pkg_id.into()
    } else {
        tail.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(id: &str, staged: &str) -> CustomSoftwareItem {
        CustomSoftwareItem {
            id: id.into(),
            name: id.into(),
            silent_args: String::new(),
            interactive_fallback: true,
            source: CustomSoftwareSource::LocalInstaller {
                source_path: PathBuf::from(staged),
                staged_filename: staged.into(),
            },
        }
    }

    fn staged(item: &CustomSoftwareItem) -> &str {
        match &item.source {
            CustomSoftwareSource::LocalInstaller {
                staged_filename, ..
            } => staged_filename,
            _ => unreachable!(),
        }
    }

    #[test]
    fn parses_winget_run_semicolon_command_list() {
        assert_eq!(
            parse_winget_input(
                "winget install -e --id Discord.Discord;winget install -e --id Valve.Steam"
            ),
            vec!["Discord.Discord", "Valve.Steam"]
        );
    }

    #[test]
    fn parses_multiline_quoted_and_bare_winget_ids() {
        let raw = "winget install --exact --id \"Obsidian.Obsidian\" --source winget\nwinget install -e --Id=Mozilla.Firefox && winget install -i=Discord.Discord\nwinget install --location \"C:\\Program Files\\My App\" Foo.Bar\nwinget install --id=-e\n7zip.7zip, VideoLAN.VLC";
        assert_eq!(
            parse_winget_input(raw),
            vec![
                "Obsidian.Obsidian",
                "Mozilla.Firefox",
                "Discord.Discord",
                "Foo.Bar",
                "7zip.7zip",
                "VideoLAN.VLC"
            ]
        );
    }

    #[test]
    fn sanitizes_paths_and_forbidden_characters() {
        for (raw, exp) in [
            (r"..\..\Windows\evil.exe", "evil.exe"),
            ("dir/sub/setup.msi", "setup.msi"),
            ("a:b?c*.exe", "a_b_c_.exe"),
            (" .. ", "installer.exe"),
            ("", "installer.exe"),
        ] {
            assert_eq!(sanitize_file_name(raw), exp);
        }
    }

    #[test]
    fn download_names_always_get_an_executable_extension() {
        for (raw, exp) in [
            ("latest", "latest.exe"),
            ("Setup.MSI", "Setup.MSI"),
            ("tool.exe", "tool.exe"),
            ("../x/run.zip", "run.zip.exe"),
        ] {
            assert_eq!(download_file_name(raw), exp);
        }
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
        let names: Vec<_> = items.iter().map(staged).collect();
        assert_eq!(
            names,
            vec![
                "setup.exe",
                "custom_2_SETUP.exe",
                "custom_3_setup.exe",
                "other.msi"
            ]
        );
    }
}
