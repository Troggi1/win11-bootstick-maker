use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SoftwareCatalogItem {
    pub id: String,
    pub name: String,
    pub winget_id: String,
    pub category: String,
    pub description: String,
    #[serde(default)]
    pub hardware_tags: Vec<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub requires_non_elevated: bool,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_location: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CustomSoftwareSource {
    WingetId {
        package_id: String,
    },
    LocalInstaller {
        source_path: PathBuf,
        staged_filename: String,
    },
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
    pub silent_args: String,
    pub interactive_fallback: bool,
}

impl CustomSoftwareItem {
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

pub fn download_file_name(name: &str) -> String {
    let safe = sanitize_file_name(name);
    if safe.to_ascii_lowercase().ends_with(".exe") || safe.to_ascii_lowercase().ends_with(".msi") {
        safe
    } else {
        format!("{safe}.exe")
    }
}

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
        let from_flag = tokens.iter().enumerate().find_map(|(i, tok)| {
            if tok.eq_ignore_ascii_case("--id") || tok.eq_ignore_ascii_case("-i") {
                tokens.get(i + 1).and_then(|t| clean(t))
            } else {
                tok.split_once('=')
                    .filter(|(f, _)| f.eq_ignore_ascii_case("--id") || f.eq_ignore_ascii_case("-i"))
                    .and_then(|(_, v)| clean(v))
            }
        });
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

    #[test]
    fn parses_winget_commands_and_sanitizes_filenames() {
        assert_eq!(
            parse_winget_input(
                "winget install -e --id Discord.Discord;winget install -e --id Valve.Steam"
            ),
            vec!["Discord.Discord", "Valve.Steam"]
        );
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

        for (raw, exp) in [
            (r"..\..\Windows\evil.exe", "evil.exe"),
            ("dir/sub/setup.msi", "setup.msi"),
            ("a:b?c*.exe", "a_b_c_.exe"),
            (" .. ", "installer.exe"),
            ("", "installer.exe"),
        ] {
            assert_eq!(sanitize_file_name(raw), exp);
        }
        for (raw, exp) in [
            ("latest", "latest.exe"),
            ("Setup.MSI", "Setup.MSI"),
            ("tool.exe", "tool.exe"),
            ("../x/run.zip", "run.zip.exe"),
        ] {
            assert_eq!(download_file_name(raw), exp);
        }
        let mk = |id: &str, staged: &str| CustomSoftwareItem {
            id: id.into(),
            name: id.into(),
            silent_args: String::new(),
            interactive_fallback: true,
            source: CustomSoftwareSource::LocalInstaller {
                source_path: PathBuf::from(staged),
                staged_filename: staged.into(),
            },
        };
        let mut items = vec![
            mk("custom_1", "setup.exe"),
            mk("custom_2", "SETUP.exe"),
            mk("custom_3", r"..\setup.exe"),
            mk("custom_4", "other.msi"),
        ];
        make_staged_filenames_unique(&mut items);
        let names: Vec<_> = items
            .iter()
            .map(|i| match &i.source {
                CustomSoftwareSource::LocalInstaller {
                    staged_filename, ..
                } => staged_filename.as_str(),
                _ => unreachable!(),
            })
            .collect();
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
