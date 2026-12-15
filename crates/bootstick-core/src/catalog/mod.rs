use std::collections::HashSet;
use std::io::Read;
use std::path::Path;

use crate::error::Result;
use crate::model::{
    software::SoftwareCatalogItem,
    tweaks::{BiosHotkeyEntry, BloatwareCatalogItem, TweakCatalogItem},
};
use crate::system::{find_winget_candidates, hidden_command, ps};

pub const PROTECTED_APPX_PREFIXES: &[&str] = &[
    "Microsoft.DesktopAppInstaller",
    "Microsoft.WindowsStore",
    "Microsoft.SecHealthUI",
    "Microsoft.VCLibs",
    "Microsoft.UI.Xaml",
    "Microsoft.NET.Native",
    "Microsoft.Services.Store",
    "Microsoft.StorePurchaseApp",
    "Microsoft.WebView2",
    "Microsoft.WindowsTerminal",
    "Microsoft.WindowsNotepad",
    "Microsoft.WindowsCalculator",
    "Microsoft.ScreenSketch",
    "Microsoft.Paint",
    "Microsoft.Windows.Photos",
    "Microsoft.HEIFImageExtension",
    "Microsoft.VP9VideoExtensions",
    "Microsoft.WebMediaExtensions",
    "Microsoft.WebpImageExtension",
];

#[derive(Debug, Clone)]
pub struct CatalogBundle {
    pub software: Vec<SoftwareCatalogItem>,
    pub bloatware: Vec<BloatwareCatalogItem>,
    pub tweaks: Vec<TweakCatalogItem>,
    pub bios_hotkeys: Vec<BiosHotkeyEntry>,
    pub warnings: Vec<String>,
}

fn parse_catalog<T: serde::de::DeserializeOwned>(
    name: &str,
    ovr: Option<String>,
    emb: &str,
    warn: &mut Vec<String>,
) -> Result<Vec<T>> {
    if let Some(raw) = ovr {
        match serde_json::from_str(raw.trim_start_matches('\u{feff}')) {
            Ok(v) => return Ok(v),
            Err(e) => warn.push(format!(
                "assets/catalogs/{name} is invalid ({e}) - the built-in catalog is used instead."
            )),
        }
    }
    Ok(serde_json::from_str(emb.trim_start_matches('\u{feff}'))?)
}

fn unique_cats<'a>(it: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut out = Vec::new();
    for c in it {
        if !out.iter().any(|e: &String| e == c) {
            out.push(c.into());
        }
    }
    out
}

impl CatalogBundle {
    pub fn load() -> Result<Self> {
        macro_rules! load_cat {
            ($file:literal, $w:expr) => {
                parse_catalog(
                    $file,
                    Self::read_override($file),
                    include_str!(concat!("../../../../assets/catalogs/", $file)),
                    $w,
                )?
            };
        }
        let mut warnings = Vec::new();
        let software = load_cat!("software.json", &mut warnings);
        let mut bloatware: Vec<BloatwareCatalogItem> = load_cat!("bloatware.json", &mut warnings);
        let tweaks = load_cat!("tweaks.json", &mut warnings);
        let bios_hotkeys = load_cat!("bios_hotkeys.json", &mut warnings);
        bloatware.retain(|i| is_safe_bloatware_pattern(&i.package_pattern));
        Ok(Self {
            software,
            bloatware,
            tweaks,
            bios_hotkeys,
            warnings,
        })
    }

    fn read_override(file: &str) -> Option<String> {
        let mut cands: Vec<_> = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("assets/catalogs").join(file)))
            .into_iter()
            .collect();
        cands.push(Path::new("assets/catalogs").join(file));
        cands
            .into_iter()
            .find(|p| p.is_file())
            .and_then(|p| std::fs::read_to_string(p).ok())
    }

    pub fn software_categories(&self) -> Vec<String> {
        unique_cats(self.software.iter().map(|s| s.category.as_str()))
    }
    pub fn tweak_categories(&self) -> Vec<String> {
        unique_cats(self.tweaks.iter().map(|t| t.category.as_str()))
    }

    pub fn find_bios_hotkey(&self, mb: &str, bios: &str) -> Option<&BiosHotkeyEntry> {
        let c = format!("{} {}", mb.to_lowercase(), bios.to_lowercase());
        self.bios_hotkeys.iter().find(|e| {
            e.vendor_keywords
                .iter()
                .any(|k| c.contains(&k.to_lowercase()))
        })
    }
}

pub fn is_protected_appx(pkg: &str) -> bool {
    let l = pkg.to_lowercase();
    PROTECTED_APPX_PREFIXES
        .iter()
        .any(|p| l.contains(&p.to_lowercase()))
}

pub fn is_safe_bloatware_pattern(pat: &str) -> bool {
    if pat.contains(';')
        || pat
            .chars()
            .any(|c| c.is_control() || matches!(c, '*' | '?' | '[' | ']' | '`'))
    {
        return false;
    }
    let t = pat.trim();
    if t == "__SPECIAL_ONEDRIVE__" {
        return true;
    }
    if t.chars().count() < 3 || is_protected_appx(t) {
        return false;
    }
    let l = t.to_lowercase();
    !PROTECTED_APPX_PREFIXES
        .iter()
        .any(|p| p.to_lowercase().contains(&l))
}

pub fn suggest_silent_args(path: &Path) -> String {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_lowercase)
        .as_deref()
    {
        Some("msi") => "/qn /norestart".into(),
        Some("exe") => {
            let mut buf = Vec::new();
            if std::fs::File::open(path)
                .ok()
                .is_some_and(|f| f.take(512 * 1024).read_to_end(&mut buf).is_ok())
            {
                let s = String::from_utf8_lossy(&buf);
                if s.contains("Inno Setup") {
                    return "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART".into();
                }
                if s.contains("Nullsoft") || s.contains("NSIS") {
                    return "/S".into();
                }
                if s.contains("WixBundle") || s.contains(".wixburn") {
                    return "/quiet /norestart".into();
                }
            }
            String::new()
        }
        _ => String::new(),
    }
}

pub fn detect_installed_catalog_apps(cat: &CatalogBundle) -> Vec<String> {
    let wg = find_winget_candidates()
        .into_iter()
        .find_map(|exe| {
            hidden_command(&exe.to_string_lossy())
                .args([
                    "list",
                    "--accept-source-agreements",
                    "--disable-interactivity",
                ])
                .output()
                .ok()
                .filter(|o| o.status.success())
        })
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    const PS: &str = "$ErrorActionPreference='SilentlyContinue'; $p=@('HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*','HKLM:\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*','HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*'); @(Get-ItemProperty $p | Where-Object { $_.DisplayName } | Select-Object -ExpandProperty DisplayName; Get-AppxPackage | Select-Object -ExpandProperty Name) | Where-Object { $_ } | Sort-Object -Unique";
    let names: Vec<String> = ps::run(PS, ps::NO_ENV)
        .map(|o| {
            o.lines()
                .map(|l| l.trim().into())
                .filter(|l: &String| !l.is_empty())
                .collect()
        })
        .unwrap_or_default();
    match_installed_catalog_apps(cat, &wg, &names)
}

pub fn match_installed_catalog_apps(
    cat: &CatalogBundle,
    wg_out: &str,
    installed: &[String],
) -> Vec<String> {
    let toks: HashSet<String> = wg_out
        .split_whitespace()
        .map(|t| t.trim().to_ascii_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    let trunc: Vec<&str> = toks
        .iter()
        .filter_map(|t| {
            t.strip_suffix('…')
                .filter(|p| p.len() >= 14 && p.contains('.'))
        })
        .collect();
    let dns: Vec<String> = installed
        .iter()
        .map(|n| n.trim().to_ascii_lowercase())
        .filter(|n| !n.is_empty())
        .collect();
    let all: Vec<String> = cat
        .software
        .iter()
        .map(|s| s.name.to_ascii_lowercase())
        .collect();
    let hit = |dn: &str, k: &str| {
        dn == k
            || dn
                .strip_prefix(k)
                .is_some_and(|r| r.starts_with([' ', '(', '-']))
    };

    let mut out = Vec::new();
    for (idx, sw) in cat.software.iter().enumerate() {
        let wid = sw.winget_id.to_ascii_lowercase();
        let keys: Vec<String> = std::iter::once(sw.name.as_str())
            .chain(sw.aliases.iter().map(String::as_str))
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        let by_name = dns.iter().any(|dn| {
            keys.iter().any(|k| {
                hit(dn, k)
                    && (dn == k
                        || !all
                            .iter()
                            .enumerate()
                            .any(|(i, o)| i != idx && o.len() > k.len() && hit(dn, o)))
            })
        });
        if (toks.contains(&wid) || trunc.iter().any(|p| wid.starts_with(p)) || by_name)
            && !out.contains(&sw.id)
        {
            out.push(sw.id.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogs_bloatware_guards_and_installed_matching_work() {
        let b = CatalogBundle::load().unwrap();
        assert!(
            b.software.len() >= 20
                && b.bloatware.len() >= 15
                && b.tweaks.len() >= 10
                && b.bios_hotkeys.len() >= 10
        );
        assert_eq!(
            b.software
                .iter()
                .map(|s| &s.id)
                .collect::<HashSet<_>>()
                .len(),
            b.software.len()
        );
        assert_eq!(
            b.bloatware
                .iter()
                .map(|i| &i.id)
                .collect::<HashSet<_>>()
                .len(),
            b.bloatware.len()
        );
        assert_eq!(
            b.tweaks.iter().map(|t| &t.id).collect::<HashSet<_>>().len(),
            b.tweaks.len()
        );
        for (id, wid) in [
            ("discord", "Discord.Discord"),
            ("steam", "Valve.Steam"),
            ("bitwarden", "Bitwarden.Bitwarden"),
            ("claude-desktop", "Anthropic.Claude"),
            ("claude-code", "Anthropic.ClaudeCode"),
            ("codex-cli", "OpenAI.Codex"),
            ("antigravity", "Google.AntigravityIDE"),
            ("nanazip", "M2Team.NanaZip"),
            ("malwarebytes", "Malwarebytes.Malwarebytes"),
            ("qbittorrent", "qBittorrent.qBittorrent"),
        ] {
            assert_eq!(
                b.software.iter().find(|s| s.id == id).unwrap().winget_id,
                wid
            );
        }
        assert_eq!(
            b.software
                .iter()
                .find(|s| s.id == "battlenet")
                .unwrap()
                .install_location
                .as_deref(),
            Some(r"%PROGRAMFILES(X86)%\Battle.net")
        );
        for rm in ["rufus", "element", "treesize", "joplin"] {
            assert!(b.software.iter().all(|s| s.id != rm));
        }
        assert_eq!(
            b.find_bios_hotkey("Micro-Star International Co., Ltd.", "AMI")
                .unwrap()
                .boot_menu_key,
            "F11"
        );

        let mut w = Vec::new();
        assert!(
            parse_catalog::<SoftwareCatalogItem>(
                "software.json",
                Some("{ bad".into()),
                include_str!("../../../../assets/catalogs/software.json"),
                &mut w
            )
            .unwrap()
            .len()
                >= 20
                && w.len() == 1
        );
        assert!(
            is_protected_appx("Microsoft.DesktopAppInstaller")
                && is_protected_appx("Microsoft.WindowsStore_22401")
                && !is_protected_appx("Microsoft.BingNews")
        );
        assert!(
            is_safe_bloatware_pattern("Microsoft.BingNews")
                && is_safe_bloatware_pattern("__SPECIAL_ONEDRIVE__")
        );
        for bad in [
            "Microsoft.Foo;a",
            ";Microsoft.BingNews",
            "Microsoft.Foo\na",
            "",
            "ab",
            "Microsoft.WindowsStore",
            "Microsoft.",
            "WindowsStore",
            "[a-z]",
            "*a*b*c*",
            "Foo?",
        ] {
            assert!(!is_safe_bloatware_pattern(bad), "{bad:?}");
        }
        let wg = "Discord Discord.Discord 1.0 winget\nSteam Valve.Steam 2.1 winget\nPDF24 geeksoftwareGmbH.PDF24Cre… 11.20 winget\nOther Vendor.Unknown 1.0 winget";
        let reg = vec![
            "Mozilla Firefox (x64 de)".into(),
            "GitHub Desktop".into(),
            "7-Zip 24.09 (x64)".into(),
            "Claude Code".into(),
            "Microsoft Visual C++ 2015-2019 Redistributable (x64)".into(),
        ];
        let hits = match_installed_catalog_apps(&b, wg, &reg);
        for ok in [
            "discord",
            "steam",
            "pdf24",
            "firefox",
            "7zip",
            "claude-code",
            "vcredist-x64",
        ] {
            assert!(hits.iter().any(|h| h == ok), "{ok} missing");
        }
        assert!(!hits.iter().any(|h| h == "git" || h == "claude-desktop"));
    }
}
