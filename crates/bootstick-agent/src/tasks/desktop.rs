//! Everything around the desktop: the Start menu entry to open Bootstick again, a tidy taskbar,
//! no Edge icons when another browser was picked, and the lookups for the "What's next" steps.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bootstick_core::catalog::CatalogBundle;
use bootstick_core::model::config::SetupConfig;
use bootstick_core::model::software::SoftwareCatalogItem;
use bootstick_core::system::registry::{
    delete_reg_value, list_value_names, read_hkcu_string, read_reg_raw, write_reg_dword,
    write_reg_raw,
};
use bootstick_core::system::{desktop_dir, ps, to_wide_z, utf16_le_to_u16};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_SZ};

/// Extras that are handled here instead of with plain registry values.
pub const TIDY_TASKBAR: &str = "tidy-taskbar";
pub const OWN_BROWSER: &str = "own-browser";
/// Its registry values hide suggestions; the ad tiles in the Start menu are removed here.
pub const NO_START_ADS: &str = "no-start-settings-ads";

/// Name of the Start menu entry; used in texts that tell the user how to come back.
pub const START_MENU_NAME: &str = "Bootstick Setup";

/// Browsers of the catalog with the name their shortcut and Windows registration start with.
const BROWSERS: [(&str, &str); 9] = [
    ("firefox", "firefox"),
    ("brave", "brave"),
    ("chrome", "google chrome"),
    ("operagx", "opera gx"),
    ("vivaldi", "vivaldi"),
    ("librewolf", "librewolf"),
    ("mullvad-browser", "mullvad browser"),
    ("zen-browser", "zen"),
    ("tor-browser", "tor browser"),
];

fn browser_key(id: &str) -> Option<&'static str> {
    BROWSERS.iter().find(|(b, _)| *b == id).map(|(_, k)| *k)
}

/// The browsers picked under "Apps", in catalog order.
pub fn chosen_browsers<'a>(
    cfg: &SetupConfig,
    cat: &'a CatalogBundle,
) -> Vec<&'a SoftwareCatalogItem> {
    cat.software
        .iter()
        .filter(|s| cfg.selected_software_ids.contains(&s.id) && browser_key(&s.id).is_some())
        .collect()
}

/// `true` if `name` is `key` or `key` plus further words ("Opera GX-Browser", "Opera GXStable").
fn starts_with_name(name: &str, key: &str) -> bool {
    name.to_lowercase().starts_with(key)
}

/// Best match for an app name: the shortest one, so "Firefox" wins over "Firefox Private Browsing".
fn shortest_match<T>(items: impl Iterator<Item = (String, T)>, key: &str) -> Option<T> {
    items
        .filter(|(n, _)| starts_with_name(n, key))
        .min_by_key(|(n, _)| n.chars().count())
        .map(|(_, t)| t)
}

/// Finds an app's shortcut in the Start menu of all users and of this user.
pub fn find_shortcut(key: &str) -> Option<PathBuf> {
    let programs = ["ProgramData", "APPDATA"]
        .iter()
        .filter_map(std::env::var_os)
        .map(|d| PathBuf::from(d).join(r"Microsoft\Windows\Start Menu\Programs"));
    let mut found = Vec::new();
    for dir in programs {
        collect_shortcuts(&dir, 2, &mut found);
    }
    shortest_match(found.into_iter(), key)
}

fn collect_shortcuts(dir: &Path, depth: u32, out: &mut Vec<(String, PathBuf)>) {
    for path in std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| Some(e.ok()?.path()))
    {
        if path.is_dir() {
            if depth > 0 {
                collect_shortcuts(&path, depth - 1, out);
            }
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
        {
            if let Some(stem) = path.file_stem() {
                out.push((stem.to_string_lossy().into_owned(), path.clone()));
            }
        }
    }
}

/// Start menu shortcut of a browser from the catalog.
pub fn browser_shortcut(id: &str) -> Option<PathBuf> {
    browser_key(id).and_then(find_shortcut)
}

/// Address of the Windows settings page where this browser becomes the default with one click.
///
/// Windows only lets the user change the default browser, so no program can do it silently.
pub fn default_browser_page(id: &str) -> String {
    const PAGE: &str = "ms-settings:defaultapps";
    const KEY: &str = r"SOFTWARE\RegisteredApplications";
    let Some(key) = browser_key(id) else {
        return PAGE.into();
    };
    for (root, param) in [
        (HKEY_LOCAL_MACHINE, "registeredAppMachine"),
        (HKEY_CURRENT_USER, "registeredAppUser"),
    ] {
        let names = list_value_names(root, KEY)
            .into_iter()
            .map(|n| (n.clone(), n));
        if let Some(name) = shortest_match(names, key) {
            return format!("{PAGE}?{param}={}", percent_encode(&name));
        }
    }
    PAGE.into()
}

fn percent_encode(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// True once links open in something else than Edge.
pub fn default_browser_is_set() -> bool {
    const KEY: &str =
        r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice";
    read_hkcu_string(KEY, "ProgId").is_some_and(|id| is_other_browser(&id))
}

fn is_other_browser(prog_id: &str) -> bool {
    !prog_id.trim().is_empty() && !prog_id.to_ascii_lowercase().starts_with("msedge")
}

/// Values are passed as environment variables, never inserted into the script.
const SHORTCUT_SCRIPT: &str = "\
$s = (New-Object -ComObject WScript.Shell).CreateShortcut($env:BOOTSTICK_LNK)\n\
$s.TargetPath = $env:BOOTSTICK_AGENT_EXE\n\
$s.Arguments = '--phase manage'\n\
$s.WorkingDirectory = Split-Path -Parent $env:BOOTSTICK_AGENT_EXE\n\
$s.Description = 'Finish the setup, add apps or change settings'\n\
$s.Save()";

/// Adds "Bootstick Setup" to the Start menu so the window can be opened again anytime.
pub fn add_start_menu_entry(work_dir: &Path) -> Result<(), String> {
    let exe = work_dir.join("bootstick-agent.exe");
    let programs = std::env::var_os("ProgramData")
        .map(|d| PathBuf::from(d).join(r"Microsoft\Windows\Start Menu\Programs"))
        .filter(|_| exe.is_file())
        .ok_or("the program file is missing")?;
    let lnk = programs.join(format!("{START_MENU_NAME}.lnk"));
    ps::run(
        SHORTCUT_SCRIPT,
        &[("BOOTSTICK_LNK", &lnk), ("BOOTSTICK_AGENT_EXE", &exe)],
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// What goes onto the taskbar.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaskbarPins {
    pub edge: bool,
    pub store: bool,
    /// Shortcuts of the chosen browsers.
    pub browsers: Vec<PathBuf>,
}

/// Taskbar layout in Microsoft's documented format. `Replace` drops the default pins.
fn taskbar_layout_xml(pins: &TaskbarPins) -> String {
    let mut apps = vec![
        r#"<taskbar:DesktopApp DesktopApplicationID="Microsoft.Windows.Explorer"/>"#.to_string(),
    ];
    apps.extend(pins.browsers.iter().map(|p| {
        format!(
            r#"<taskbar:DesktopApp DesktopApplicationLinkPath="{}"/>"#,
            xml_escape(&p.to_string_lossy())
        )
    }));
    if pins.edge {
        apps.push(r#"<taskbar:DesktopApp DesktopApplicationID="MSEdge"/>"#.into());
    }
    if pins.store {
        apps.push(
            r#"<taskbar:UWA AppUserModelID="Microsoft.WindowsStore_8wekyb3d8bbwe!App"/>"#.into(),
        );
    }
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<LayoutModificationTemplate xmlns="http://schemas.microsoft.com/Start/2014/LayoutModification" xmlns:defaultlayout="http://schemas.microsoft.com/Start/2014/FullDefaultLayout" xmlns:start="http://schemas.microsoft.com/Start/2014/StartLayout" xmlns:taskbar="http://schemas.microsoft.com/Start/2014/TaskbarLayout" Version="1">
  <CustomTaskbarLayoutCollection PinListPlacement="Replace">
    <defaultlayout:TaskbarLayout>
      <taskbar:TaskbarPinList>
        {}
      </taskbar:TaskbarPinList>
    </defaultlayout:TaskbarLayout>
  </CustomTaskbarLayoutCollection>
</LayoutModificationTemplate>
"#,
        apps.join("\n        ")
    )
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

const LAYOUT_POLICY_KEY: &str = r"Software\Policies\Microsoft\Windows\Explorer";
const TASKBAND_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Taskband";

/// Applies the pins once and hands the taskbar back to the user.
///
/// Windows only takes over a pin list while its layout policy is active, so the policy is switched
/// on, Explorer restarted, and the policy switched off again; afterwards everything can be pinned
/// and unpinned as usual. `reset` also forgets the current pins, exactly like on a new account; only
/// use it during the first setup, before the user pinned anything.
pub fn apply_taskbar(work_dir: &Path, pins: &TaskbarPins, reset: bool) -> Result<(), String> {
    let file = work_dir.join("taskbar.xml");
    std::fs::write(&file, taskbar_layout_xml(pins))
        .map_err(|e| format!("Could not save the taskbar layout: {e}"))?;
    let path: Vec<u8> = to_wide_z(&file)
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect();
    write_reg_raw(
        HKEY_CURRENT_USER,
        LAYOUT_POLICY_KEY,
        "StartLayoutFile",
        REG_SZ,
        &path,
    )
    .and_then(|()| write_reg_dword(HKEY_CURRENT_USER, LAYOUT_POLICY_KEY, "LockedStartLayout", 1))
    .map_err(|code| format!("Could not set the taskbar layout (Windows error {code})"))?;

    if reset {
        for v in list_value_names(HKEY_CURRENT_USER, TASKBAND_KEY) {
            delete_reg_value(HKEY_CURRENT_USER, TASKBAND_KEY, &v);
        }
        if let Some(dir) = std::env::var_os("APPDATA").map(|d| {
            PathBuf::from(d).join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar")
        }) {
            let mut links = Vec::new();
            collect_shortcuts(&dir, 0, &mut links);
            for (_, link) in links {
                let _ = std::fs::remove_file(link);
            }
        }
    }
    let _ = ps::command(super::RESTART_EXPLORER_SCRIPT, ps::NO_ENV).output();
    // Explorer writes its new pin list shortly after the start.
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(20)
        && read_reg_raw(HKEY_CURRENT_USER, TASKBAND_KEY, "Favorites").is_none()
    {
        std::thread::sleep(Duration::from_millis(500));
    }
    std::thread::sleep(Duration::from_secs(5));
    // Always unlock, otherwise the user could not pin or unpin anything.
    write_reg_dword(HKEY_CURRENT_USER, LAYOUT_POLICY_KEY, "LockedStartLayout", 0)
        .map_err(|code| format!("Could not unlock the taskbar (Windows error {code})"))
}

/// The apps Windows pins to the Start menu by itself, without the ads for apps that are not
/// installed (WhatsApp, Adobe Express, LinkedIn, ...). Windows skips the ones that were removed.
const START_APPS: [&str; 10] = [
    "Microsoft.OutlookForWindows_8wekyb3d8bbwe!Microsoft.OutlookforWindows",
    "Microsoft.WindowsStore_8wekyb3d8bbwe!App",
    "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel",
    "Microsoft.Windows.Photos_8wekyb3d8bbwe!App",
    "Microsoft.GamingApp_8wekyb3d8bbwe!Microsoft.Xbox.App",
    "Microsoft.Paint_8wekyb3d8bbwe!App",
    "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App",
    "Microsoft.WindowsAlarms_8wekyb3d8bbwe!App",
    "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App",
    "Microsoft.ScreenSketch_8wekyb3d8bbwe!App",
];

/// Start menu tiles in Microsoft's documented format. The paths have to be complete: Windows
/// expands placeholders without escaping the backslashes, which makes the list unreadable.
fn start_pins_json(first: &[PathBuf], last: Option<&Path>) -> String {
    let link = |p: &Path| serde_json::json!({ "desktopAppLink": p.to_string_lossy() });
    let pins: Vec<_> = first
        .iter()
        .map(|p| link(p))
        .chain(
            START_APPS
                .iter()
                .map(|id| serde_json::json!({ "packagedAppId": id })),
        )
        .chain(last.map(link))
        .collect();
    serde_json::json!({ "applyOnce": true, "pinnedList": pins }).to_string()
}

const RESTART_START_MENU_SCRIPT: &str =
    "Stop-Process -Name StartMenuExperienceHost -Force -ErrorAction SilentlyContinue; Start-Sleep -Seconds 7";

/// Replaces the default Start menu tiles once and hands the Start menu back to the user, in the
/// same way as [`apply_taskbar`]. `browsers` take the place of Edge.
pub fn apply_start_pins(browsers: &[PathBuf]) -> Result<(), String> {
    const ON: &str = "ConfigureStartPins";
    const LIST: &str = "ConfigureStartPinsJSON";
    let programs = |var: &str| {
        std::env::var_os(var)
            .map(|d| PathBuf::from(d).join(r"Microsoft\Windows\Start Menu\Programs"))
    };
    let edge: Vec<_> = programs("ProgramData")
        .map(|d| d.join("Microsoft Edge.lnk"))
        .into_iter()
        .collect();
    let explorer = programs("APPDATA").map(|d| d.join("File Explorer.lnk"));
    let json = start_pins_json(
        if browsers.is_empty() { &edge } else { browsers },
        explorer.as_deref(),
    );
    let raw: Vec<u8> = json
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    let set = write_reg_raw(HKEY_CURRENT_USER, LAYOUT_POLICY_KEY, LIST, REG_SZ, &raw)
        .and_then(|()| write_reg_dword(HKEY_CURRENT_USER, LAYOUT_POLICY_KEY, ON, 1));
    if set.is_ok() {
        let _ = ps::command(RESTART_START_MENU_SCRIPT, ps::NO_ENV).output();
    }
    // Always release it, otherwise the user could not change the tiles.
    for v in [ON, LIST] {
        delete_reg_value(HKEY_CURRENT_USER, LAYOUT_POLICY_KEY, v);
    }
    set.map_err(|code| format!("Could not set the Start menu tiles (Windows error {code})"))?;
    let _ = ps::command(RESTART_START_MENU_SCRIPT, ps::NO_ENV).output();
    Ok(())
}

/// For the log: which of the Microsoft pins are on the taskbar now.
pub fn describe_pins() -> String {
    let Some((_, raw)) = read_reg_raw(HKEY_CURRENT_USER, TASKBAND_KEY, "Favorites") else {
        return "no pin list found".into();
    };
    let has = |needle: &str| {
        [0, 1].iter().any(|&skip| {
            String::from_utf16_lossy(&utf16_le_to_u16(raw.get(skip..).unwrap_or_default()))
                .contains(needle)
        })
    };
    format!(
        "Edge: {}, Store: {}, Copilot: {}",
        has("MSEdge"),
        has("Microsoft.WindowsStore"),
        has("Microsoft.Copilot")
    )
}

/// Deletes the Edge icons from the desktop (Edge itself stays installed).
pub fn remove_edge_icons() -> usize {
    std::env::var_os("PUBLIC")
        .map(|d| PathBuf::from(d).join("Desktop"))
        .into_iter()
        .chain(desktop_dir())
        .filter(|d| std::fs::remove_file(d.join("Microsoft Edge.lnk")).is_ok())
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_browser_of_the_catalog_is_known() {
        let cat = CatalogBundle::load().unwrap();
        let ids: Vec<_> = cat
            .software
            .iter()
            .filter(|s| s.category == "Browsers")
            .map(|s| s.id.as_str())
            .collect();
        assert!(ids.len() >= 5);
        for id in ids {
            assert!(browser_key(id).is_some(), "{id}");
        }
        for (id, _) in BROWSERS {
            assert!(cat.software.iter().any(|s| s.id == id), "{id}");
        }
    }

    #[test]
    fn picks_the_plain_shortcut_and_registration() {
        let pick = |names: &[&str], key: &str| {
            shortest_match(names.iter().map(|n| (n.to_string(), n.to_string())), key)
        };
        assert_eq!(
            pick(&["Firefox Private Browsing", "Firefox", "Fire"], "firefox").as_deref(),
            Some("Firefox")
        );
        assert_eq!(
            pick(&["Microsoft Edge", "Firefox-308046B0AF4A39CB"], "firefox").as_deref(),
            Some("Firefox-308046B0AF4A39CB")
        );
        assert_eq!(
            pick(&["Opera GX-Browser"], "opera gx").as_deref(),
            Some("Opera GX-Browser")
        );
        assert_eq!(pick(&["Microsoft Edge"], "brave"), None);
    }

    #[test]
    fn taskbar_layout_lists_only_the_wanted_pins() {
        let xml = taskbar_layout_xml(&TaskbarPins {
            browsers: vec![r"C:\Start Menu\Tom & Ana\Firefox.lnk".into()],
            ..Default::default()
        });
        for s in [
            r#"PinListPlacement="Replace""#,
            "Microsoft.Windows.Explorer",
            r"C:\Start Menu\Tom &amp; Ana\Firefox.lnk",
        ] {
            assert!(xml.contains(s), "{s}");
        }
        assert!(!xml.contains("MSEdge") && !xml.contains("WindowsStore"));

        let xml = taskbar_layout_xml(&TaskbarPins {
            edge: true,
            store: true,
            browsers: Vec::new(),
        });
        assert!(xml.contains("MSEdge") && xml.contains("WindowsStore"));
    }

    #[test]
    fn start_menu_tiles_have_the_browser_first_and_no_ads() {
        let json = start_pins_json(
            &[r"C:\Start Menu\Firefox.lnk".into()],
            Some(Path::new(r"C:\Users\Ana\File Explorer.lnk")),
        );
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        let pins = v["pinnedList"].as_array().unwrap();
        assert_eq!(pins.len(), 12);
        assert_eq!(pins[0]["desktopAppLink"], r"C:\Start Menu\Firefox.lnk");
        assert_eq!(
            pins[11]["desktopAppLink"],
            r"C:\Users\Ana\File Explorer.lnk"
        );
        for ad in ["Solitaire", "WhatsApp", "Adobe", "LinkedIn", "%"] {
            assert!(!json.contains(ad), "{ad}");
        }
        let cat = CatalogBundle::load().unwrap();
        for id in [TIDY_TASKBAR, OWN_BROWSER, NO_START_ADS] {
            assert!(cat.tweaks.iter().any(|t| t.id == id), "{id}");
        }
    }

    #[test]
    fn default_browser_page_and_check() {
        assert_eq!(default_browser_page("vlc"), "ms-settings:defaultapps");
        assert!(default_browser_page("firefox").starts_with("ms-settings:defaultapps"));
        assert_eq!(percent_encode("Google Chrome"), "Google%20Chrome");
        assert!(is_other_browser("FirefoxURL-308046B0AF4A39CB"));
        assert!(!is_other_browser("MSEdgeHTM"));
        assert!(!is_other_browser(""));
    }
}
