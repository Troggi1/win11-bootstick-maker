//! Built-in and overrideable catalogs for software packages, bloatware removal, privacy/system
//! tweaks, and motherboard BIOS/Boot Menu hotkeys, plus offline matching of installed apps and
//! installer silent-switch heuristics.

use std::collections::{BTreeSet, HashSet};
use std::io::Read;
use std::path::Path;

use crate::error::Result;
use crate::model::{
    software::SoftwareCatalogItem,
    tweaks::{BiosHotkeyEntry, BloatwareCatalogItem, TweakCatalogItem, TweakSection},
};
use crate::system::{find_winget_candidates, hidden_command, ps};

/// Critical Windows system AppX packages that must NEVER be removed.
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

/// Loaded collection of all software, bloatware, tweak, and BIOS hotkey catalogs.
#[derive(Debug, Clone)]
pub struct CatalogBundle {
    pub software: Vec<SoftwareCatalogItem>,
    pub bloatware: Vec<BloatwareCatalogItem>,
    pub tweaks: Vec<TweakCatalogItem>,
    pub bios_hotkeys: Vec<BiosHotkeyEntry>,
    /// Problems with override files that were replaced by the embedded catalog (shown in the UI).
    pub warnings: Vec<String>,
}

/// Parses an override catalog if present and valid, otherwise falls back to the embedded JSON.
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
    /// Loads embedded catalogs and optionally overrides them if `assets/catalogs/*.json` exists
    /// next to the running binary or current working directory.
    ///
    /// A broken override file never prevents the app from starting: it falls back to the embedded
    /// catalog and the problem is reported in [`CatalogBundle::warnings`].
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
        // Enforce safety guard even if an external catalog override tried to include a protected
        // package (or substring of one), wildcard/metacharacter, overly broad, or ';'-delimited
        // pattern (the agent joins patterns with ';' for PowerShell).
        bloatware.retain(|i| i.patterns().all(is_safe_bloatware_pattern));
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

    /// True when an enabled tweak changes something `Undo_Bootstick_Tweaks.ps1` can revert. Tweaks
    /// without actions (e.g. the BitLocker one) are applied by Windows Setup itself.
    pub fn has_undoable_tweaks(&self, enabled: &BTreeSet<String>) -> bool {
        self.tweaks
            .iter()
            .any(|t| !t.actions.is_empty() && enabled.contains(&t.id))
    }

    /// Returns distinct software categories in catalog order.
    pub fn software_categories(&self) -> Vec<String> {
        unique_cats(self.software.iter().map(|s| s.category.as_str()))
    }

    /// Returns the settings of one section in catalog order, split by their headings.
    pub fn tweak_groups(&self, section: TweakSection) -> Vec<(&str, Vec<&TweakCatalogItem>)> {
        let mut out: Vec<(&str, Vec<_>)> = Vec::new();
        for t in self.tweaks.iter().filter(|t| t.section() == section) {
            match out.iter_mut().find(|(g, _)| *g == t.group) {
                Some((_, items)) => items.push(t),
                None => out.push((&t.group, vec![t])),
            }
        }
        out
    }

    /// Finds the first BIOS/Boot Menu hotkey entry matching the motherboard or BIOS vendor.
    pub fn find_bios_hotkey(&self, mb: &str, bios: &str) -> Option<&BiosHotkeyEntry> {
        let c = format!("{} {}", mb.to_lowercase(), bios.to_lowercase());
        self.bios_hotkeys.iter().find(|e| {
            e.vendor_keywords
                .iter()
                .any(|k| c.contains(&k.to_lowercase()))
        })
    }
}

/// Returns true if the package name matches a critical Windows system component.
pub fn is_protected_appx(pkg: &str) -> bool {
    let l = pkg.to_lowercase();
    PROTECTED_APPX_PREFIXES
        .iter()
        .any(|p| l.contains(&p.to_lowercase()))
}

/// Validates a bloatware pattern before catalog acceptance or removal.
///
/// Rejects `;` (used as batch delimiter in the agent), control characters, PowerShell wildcard and
/// escape metacharacters (`*`, `?`, `[`, `]`, `` ` ``), overly broad patterns (`< 3` chars),
/// protected Windows components, and substrings that would match a protected component prefix.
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

/// Suggests silent installer switches based on file extension and lightweight binary inspection.
pub fn suggest_silent_args(path: &Path) -> String {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_lowercase)
        .as_deref()
    {
        Some("msi") => "/qn /norestart".into(),
        Some("exe") => {
            // Read first 512 KB to detect common installer frameworks (Inno Setup, NSIS, WiX Burn).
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
                // ".wixburn" is the WiX Burn section name; a bare "Burn" matches far too much.
                if s.contains("WixBundle") || s.contains(".wixburn") {
                    return "/quiet /norestart".into();
                }
            }
            String::new()
        }
        _ => String::new(),
    }
}

/// Scans the current Windows PC and returns ONLY the `id`s of apps from our built-in
/// `catalogs.software` catalog that are already installed (via WinGet IDs + Uninstall registry).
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

/// Pure matching helper (testable offline without touching the system).
///
/// Matches installed apps by exact WinGet ID, console-truncated WinGet ID prefix (`…`), or
/// Uninstall/AppX display name and aliases — preferring longer catalog app name matches so a
/// more specific app like `"Claude Code"` does not also match `"Claude"`.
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
    // WinGet sometimes truncates very long package IDs in narrow consoles with '…' (U+2026).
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
        // Prefer the more specific catalog entry when another catalog app name is a longer prefix
        // match (e.g. "Claude Code" matches `claude-code`, not `claude-desktop` ("Claude")).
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
    use crate::model::tweaks::TweakAction;

    #[test]
    fn embedded_catalogs_parse_cleanly() {
        let b = CatalogBundle::load().expect("catalogs should load");
        assert!(b.software.len() >= 20);
        assert!(b.bloatware.len() >= 15);
        assert!(b.tweaks.len() >= 10);
        assert!(b.bios_hotkeys.len() >= 10);

        // Catalog IDs stay unique across software, bloatware, and tweaks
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

        // Core apps, AI coding tools, and requested additions (IDs verified against winget source)
        for (id, wid) in [
            ("discord", "Discord.Discord"),
            ("steam", "Valve.Steam"),
            ("bitwarden", "Bitwarden.Bitwarden"),
            ("claude-desktop", "Anthropic.Claude"),
            ("claude-code", "Anthropic.ClaudeCode"),
            ("codex-cli", "OpenAI.Codex"),
            ("antigravity", "Google.AntigravityIDE"),
            ("malwarebytes", "Malwarebytes.Malwarebytes"),
            ("qbittorrent", "qBittorrent.qBittorrent"),
        ] {
            let item = b
                .software
                .iter()
                .find(|s| s.id == id)
                .unwrap_or_else(|| panic!("catalog entry '{id}' missing"));
            assert_eq!(item.winget_id, wid);
        }

        // Every app can either be installed automatically or has an official page.
        for s in &b.software {
            match &s.download_page {
                Some(p) => assert!(p.starts_with("https://") && s.winget_id.is_empty()),
                None => assert!(!s.winget_id.is_empty(), "{}", s.id),
            }
        }

        // Battle.net's manifest has InstallLocationRequired: true -> winget needs --location
        assert_eq!(
            b.software
                .iter()
                .find(|s| s.id == "battlenet")
                .unwrap()
                .install_location
                .as_deref(),
            Some(r"%PROGRAMFILES(X86)%\Battle.net")
        );

        // Removed on request: Rufus, Element, TreeSize Free, Joplin
        for rm in ["rufus", "element", "treesize", "joplin"] {
            assert!(
                b.software.iter().all(|s| s.id != rm),
                "'{rm}' should be gone"
            );
        }
    }

    #[test]
    fn bios_hotkey_lookup_works() {
        let b = CatalogBundle::load().unwrap();
        let msi = b.find_bios_hotkey("Micro-Star International Co., Ltd.", "AMI");
        assert!(msi.is_some());
        assert_eq!(msi.unwrap().boot_menu_key, "F11");
    }

    #[test]
    fn broken_override_falls_back_to_embedded_catalog() {
        let mut warnings = Vec::new();
        let items: Vec<SoftwareCatalogItem> = parse_catalog(
            "software.json",
            Some("{ bad".into()),
            include_str!("../../../../assets/catalogs/software.json"),
            &mut warnings,
        )
        .expect("must fall back instead of failing");
        assert!(items.len() >= 20);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("software.json"));

        // A valid override is used as-is without a warning
        let mut ok_warnings = Vec::new();
        let ok_items: Vec<BiosHotkeyEntry> = parse_catalog(
            "bios_hotkeys.json",
            Some("[]".into()),
            "[]",
            &mut ok_warnings,
        )
        .unwrap();
        assert!(ok_items.is_empty());
        assert!(ok_warnings.is_empty());
    }

    #[test]
    fn protected_appx_cannot_be_removed() {
        assert!(is_protected_appx("Microsoft.DesktopAppInstaller"));
        assert!(is_protected_appx("Microsoft.WindowsStore_22401"));
        assert!(is_protected_appx(
            "Microsoft.WindowsStore_22401.1401.0.0_x64"
        ));
        assert!(is_protected_appx("Microsoft.SecHealthUI"));
        assert!(!is_protected_appx("Microsoft.BingNews"));
        assert!(!is_protected_appx("Clipchamp.Clipchamp"));
    }

    #[test]
    fn bloatware_catalog_rejects_injection_wildcards_and_protected_patterns() {
        assert!(is_safe_bloatware_pattern("Microsoft.BingNews"));
        assert!(is_safe_bloatware_pattern("__SPECIAL_ONEDRIVE__"));
        for bad in [
            "Microsoft.Foo;a",
            ";Microsoft.BingNews",
            "Microsoft.BingNews;",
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
    }

    #[test]
    fn teams_entry_covers_the_current_and_the_older_package_name() {
        let b = CatalogBundle::load().unwrap();
        let teams = b.bloatware.iter().find(|i| i.id == "teams-personal");
        let patterns: Vec<_> = teams
            .expect("must pass the safety guard")
            .patterns()
            .collect();
        assert_eq!(patterns, ["MicrosoftTeams", "MSTeams"]);
    }

    #[test]
    fn every_setting_is_sorted_explained_and_can_be_undone() {
        let b = CatalogBundle::load().unwrap();
        // Words a normal user should not have to know
        let tech = [
            "telemetry",
            "registry",
            "policy",
            "gpu",
            "unattend",
            "appx",
            "scheme",
            "dword",
        ];
        let texts = b
            .bloatware
            .iter()
            .map(|i| (&i.name, &i.description))
            .chain(b.tweaks.iter().map(|t| (&t.name, &t.description)));
        for (name, text) in texts {
            assert!((5..=150).contains(&text.chars().count()), "{name}: {text}");
            assert!(text.ends_with('.'), "{name}");
            assert!(name.chars().count() <= 38, "{name} is too long");
            let l = format!("{name} {text}").to_lowercase();
            assert!(!tech.iter().any(|t| l.contains(t)), "{name}: {text}");
        }
        for t in &b.tweaks {
            assert!(
                ["Bloat", "Privacy", "Extras"].contains(&t.category.as_str()),
                "{}",
                t.id
            );
            assert_eq!(t.group.is_empty(), t.category != "Extras", "{}", t.id);
            for a in &t.actions {
                if let TweakAction::Registry { original_value, .. } = a {
                    assert!(original_value.is_some(), "{} cannot be undone", t.id);
                }
            }
        }
        let groups = b.tweak_groups(TweakSection::Extras);
        let names: Vec<_> = groups.iter().map(|(g, _)| *g).collect();
        assert_eq!(
            names,
            [
                "Taskbar and Start",
                "File Explorer",
                "Helpful",
                "Power and gaming"
            ]
        );
    }

    #[test]
    fn undoable_tweaks_exclude_entries_without_actions() {
        let b = CatalogBundle::load().unwrap();
        let has =
            |ids: &[&str]| b.has_undoable_tweaks(&ids.iter().map(|s| s.to_string()).collect());
        assert!(!has(&[]));
        assert!(!has(&["disable-bitlocker-auto"]));
        assert!(has(&["disable-bitlocker-auto", "dark-mode"]));
    }

    #[test]
    fn matches_only_installed_catalog_apps_without_false_positives() {
        let b = CatalogBundle::load().unwrap();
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
        // Must NOT false-positive "GitHub Desktop" as "git" or "Claude Code" as "claude-desktop"
        assert!(!hits.iter().any(|h| h == "git" || h == "claude-desktop"));
        // Must ONLY contain IDs from our catalog
        assert!(hits.iter().all(|id| b.software.iter().any(|s| &s.id == id)));
    }
}
