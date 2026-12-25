//! Everything around the desktop: the Start menu entry to open Bootstick again, a tidy taskbar,
//! no Edge icons when another browser was picked, and the lookups for the "Next Steps" steps.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bootstick_core::catalog::CatalogBundle;
use bootstick_core::model::config::SetupConfig;
use bootstick_core::model::software::SoftwareCatalogItem;
use bootstick_core::system::registry::{
    delete_reg_value, list_value_names, read_reg_raw, write_reg_dword, write_reg_raw,
};
use bootstick_core::system::{desktop_dir, ps, to_wide_z, utf16_le_to_u16};
use windows::core::{Owned, PWSTR};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_SZ};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
    VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

/// Name of the program on the stick, and of the Start menu entry while the setup is unfinished;
/// used in texts that tell the user how to come back.
pub const START_MENU_NAME: &str = "Bootstick Setup";

/// Browsers of the catalog with the name their shortcut and Windows registration start with.
const BROWSERS: [(&str, &str); 7] = [
    ("firefox", "firefox"),
    ("brave", "brave"),
    ("chrome", "google chrome"),
    ("operagx", "opera gx"),
    ("vivaldi", "vivaldi"),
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

/// Names an app can have in the Start menu.
pub fn shortcut_names(app: &SoftwareCatalogItem) -> Vec<String> {
    if app.shortcut_names.is_empty() {
        vec![app.name.clone()]
    } else {
        app.shortcut_names.clone()
    }
}

/// Best Start menu entry for an app: the exact name, otherwise the shortest one that starts with it
/// ("Blender 5.1" for "Blender", but never "Uninstall ..." or "Earth" for "EA").
fn pick_entry<'a, T>(names: &[String], entries: &'a [(String, T)]) -> Option<&'a (String, T)> {
    let entries = || entries.iter().map(|e| (e.0.trim().to_lowercase(), e));
    let names: Vec<_> = names.iter().map(|n| n.trim().to_lowercase()).collect();
    let exact = names
        .iter()
        .find_map(|n| entries().find(|(e, _)| e == n).map(|(_, e)| e));
    exact.or_else(|| {
        names.iter().filter(|n| !n.is_empty()).find_map(|n| {
            entries()
                .filter(|(e, _)| {
                    e.strip_prefix(n.as_str())
                        .is_some_and(|rest| !rest.starts_with(char::is_alphanumeric))
                        && !["uninstall", "help", "manual", "website", "readme"]
                            .iter()
                            .any(|w| e.contains(w))
                })
                .min_by_key(|(e, _)| e.chars().count())
                .map(|(_, e)| e)
        })
    })
}

/// Apps from the Store format have no shortcut file, only an ID.
const STORE_APPS_SCRIPT: &str = "Get-StartApps | Where-Object { $_.AppID -like '*!*' } | ForEach-Object { $_.Name + [char]9 + $_.AppID }";
const STORE_SHORTCUT_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$s = (New-Object -ComObject WScript.Shell).CreateShortcut($env:BOOTSTICK_LNK)
$s.TargetPath = "shell:AppsFolder\$env:BOOTSTICK_APP_ID"
$s.Save()"#;

/// Puts a shortcut of each app on the desktop, unless the installer already did. `apps`: names of
/// each app, best one first. Returns the names of the new shortcuts.
pub fn add_desktop_shortcuts(apps: &[Vec<String>]) -> Vec<String> {
    let Some(desktop) = desktop_dir() else {
        return Vec::new();
    };
    let mut present = Vec::new();
    collect_shortcuts(&desktop, 0, &mut present);
    if let Some(public) = std::env::var_os("PUBLIC") {
        collect_shortcuts(&PathBuf::from(public).join("Desktop"), 0, &mut present);
    }
    let mut start_menu = Vec::new();
    for var in ["ProgramData", "APPDATA"] {
        if let Some(dir) = std::env::var_os(var) {
            let programs = PathBuf::from(dir).join(r"Microsoft\Windows\Start Menu\Programs");
            collect_shortcuts(&programs, 2, &mut start_menu);
        }
    }
    let mut store_apps: Option<Vec<(String, String)>> = None;
    let mut added = Vec::new();
    for names in apps.iter().filter(|n| pick_entry(n, &present).is_none()) {
        if let Some((name, file)) = pick_entry(names, &start_menu) {
            if std::fs::copy(file, desktop.join(format!("{name}.lnk"))).is_ok() {
                added.push(name.clone());
            }
            continue;
        }
        let store_apps = store_apps.get_or_insert_with(|| {
            ps::run(STORE_APPS_SCRIPT, ps::NO_ENV)
                .unwrap_or_default()
                .lines()
                .filter_map(|l| l.trim().split_once('\t'))
                .map(|(n, id)| (n.to_string(), id.to_string()))
                .collect()
        });
        if let Some((name, id)) = pick_entry(names, store_apps) {
            let file: String = name
                .chars()
                .filter(|c| !r#"\/:*?"<>|"#.contains(*c))
                .collect();
            let lnk = desktop.join(format!("{file}.lnk"));
            let env = [
                ("BOOTSTICK_LNK", lnk.as_os_str()),
                ("BOOTSTICK_APP_ID", std::ffi::OsStr::new(id)),
            ];
            if ps::run(STORE_SHORTCUT_SCRIPT, &env).is_ok() {
                added.push(name.clone());
            }
        }
    }
    added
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

/// Values are passed as environment variables, never inserted into the script.
const SHORTCUT_SCRIPT: &str = "\
$s = (New-Object -ComObject WScript.Shell).CreateShortcut($env:BOOTSTICK_LNK)\n\
$s.TargetPath = $env:BOOTSTICK_AGENT_EXE\n\
$s.Arguments = '--phase manage'\n\
$s.WorkingDirectory = Split-Path -Parent $env:BOOTSTICK_AGENT_EXE\n\
$s.Description = 'Finish the setup, add apps or change settings'\n\
$s.Save()";

fn start_menu_entry() -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|d| {
        PathBuf::from(d)
            .join(r"Microsoft\Windows\Start Menu\Programs")
            .join(format!("{START_MENU_NAME}.lnk"))
    })
}

/// Adds "Bootstick Setup" to the Start menu so an unfinished setup can be continued.
pub fn add_start_menu_entry(work_dir: &Path) -> Result<(), String> {
    let exe = work_dir.join("bootstick-agent.exe");
    let lnk = start_menu_entry()
        .filter(|_| exe.is_file())
        .ok_or("the program file is missing")?;
    ps::run(
        SHORTCUT_SCRIPT,
        &[("BOOTSTICK_LNK", &lnk), ("BOOTSTICK_AGENT_EXE", &exe)],
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

pub fn remove_start_menu_entry() {
    if let Some(lnk) = start_menu_entry() {
        let _ = std::fs::remove_file(lnk);
    }
}

const LOCATION_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\location";
const LOCATION_REQUESTS: &str = "ShowGlobalPrompts";

/// Holds back the window "Let apps access your location?" (Battle.net asks right away). Returns
/// `false` if the user already decided about it.
pub fn pause_location_requests() -> bool {
    read_reg_raw(HKEY_CURRENT_USER, LOCATION_KEY, LOCATION_REQUESTS).is_none()
        && write_reg_dword(HKEY_CURRENT_USER, LOCATION_KEY, LOCATION_REQUESTS, 0).is_ok()
}

/// Apps may ask again, like in every Windows.
pub fn resume_location_requests() {
    delete_reg_value(HKEY_CURRENT_USER, LOCATION_KEY, LOCATION_REQUESTS);
}

/// Prints `ACTIVE` once Windows is activated. Keys are only handed to Windows, never printed.
///
/// Windows often tries before the Wi-Fi is connected, fails and waits for hours. So it is asked again
/// here; if that is not enough, with the key the PC maker stored in the mainboard.
const ACTIVATE_SCRIPT: &str = r#"
$windows = '55c92734-d682-4d71-983e-d6ec3f16059f'
$fields = 'ID', 'ApplicationID', 'PartialProductKey', 'LicenseStatus', 'LicenseIsAddon'
function Get-License { @(Get-CimInstance SoftwareLicensingProduct -Property $fields -ErrorAction SilentlyContinue | Where-Object { $_.ApplicationID -eq $windows -and $_.PartialProductKey -and -not $_.LicenseIsAddon }) }
function Test-Active { @(Get-License | Where-Object { $_.LicenseStatus -eq 1 }).Count -gt 0 }
function Invoke-Activation {
    foreach ($try in 1..2) {
        foreach ($l in Get-License) { try { $null = Invoke-CimMethod -InputObject $l -MethodName Activate -ErrorAction Stop } catch {} }
        if (Test-Active) { return }
        Start-Sleep -Seconds 5
    }
}
foreach ($try in 1..5) { if (Get-License) { break }; Start-Sleep -Seconds 3 }
if (-not (Get-License)) { 'NOT ACTIVE'; exit }
if (-not (Test-Active)) { Invoke-Activation }
if (-not (Test-Active)) {
    $service = Get-CimInstance SoftwareLicensingService -ErrorAction SilentlyContinue
    if ($service.OA3xOriginalProductKey) {
        try {
            $null = Invoke-CimMethod -InputObject $service -MethodName InstallProductKey -Arguments @{ ProductKey = $service.OA3xOriginalProductKey } -ErrorAction Stop
            $null = Invoke-CimMethod -InputObject $service -MethodName RefreshLicenseStatus -ErrorAction Stop
            Invoke-Activation
        } catch {}
    }
}
if (Test-Active) { 'ACTIVE' } else { 'NOT ACTIVE' }"#;

/// Whether the Start menu is open. Windows opens it by itself at the very first sign-in.
pub fn start_menu_is_open() -> bool {
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    // SAFETY: all out-pointers are valid for the calls, and the process handle is closed by
    // `Owned`. A window that is gone in the meantime only makes the calls fail.
    let path = unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let process = Owned::new(process);
        if QueryFullProcessImageNameW(
            *process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_err()
        {
            return false;
        }
        String::from_utf16_lossy(&buf[..len as usize])
    };
    ["StartMenuExperienceHost.exe", "SearchHost.exe"]
        .iter()
        .any(|name| path.ends_with(name))
}

/// Closes the open Start menu like the user would. Windows does not let another window come to the
/// front of it.
pub fn press_escape() {
    let key = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_ESCAPE,
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    let inputs = [key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)];
    // SAFETY: `inputs` holds two complete keyboard events, and the size is the one of `INPUT`.
    unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
}

/// Activates Windows with the license of this PC and returns whether it is activated now.
pub fn activate_windows() -> bool {
    ps::run_with_timeout_cancel(ACTIVATE_SCRIPT, ps::NO_ENV, Duration::from_secs(240), None)
        .is_ok_and(|out| out.lines().any(|l| l.trim() == "ACTIVE"))
}

/// Windows applies a design only through its settings page, so that page is closed again, unless the
/// user had the settings open anyway. Prints `DONE` once the design is active.
const DESIGN_SCRIPT: &str = r#"
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes'
$file = $env:BOOTSTICK_DESIGN
function Test-Design { (Get-ItemProperty $key -ErrorAction SilentlyContinue).CurrentTheme -eq $file }
if (Test-Design) { 'DONE'; exit }
$open = [bool](Get-Process SystemSettings -ErrorAction SilentlyContinue)
Start-Process "$env:SystemRoot\System32\rundll32.exe" -ArgumentList "$env:SystemRoot\System32\themecpl.dll,OpenThemeAction $file"
$end = (Get-Date).AddSeconds(20)
while (-not (Test-Design) -and (Get-Date) -lt $end) { Start-Sleep -Milliseconds 500 }
Start-Sleep -Seconds 3
if (-not $open) { Stop-Process -Name SystemSettings -Force -ErrorAction SilentlyContinue }
if (Test-Design) { 'DONE' }"#;

/// Switches to "Windows (light)" or "Windows (dark)", including the matching wallpaper.
pub fn apply_design(dark: bool) -> bool {
    let name = if dark { "dark.theme" } else { "aero.theme" };
    let file =
        PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()))
            .join(r"Resources\Themes")
            .join(name);
    file.is_file()
        && ps::run_with_timeout_cancel(
            DESIGN_SCRIPT,
            &[("BOOTSTICK_DESIGN", &file)],
            Duration::from_secs(60),
            None,
        )
        .is_ok_and(|out| out.lines().any(|l| l.trim() == "DONE"))
}

/// What goes onto the taskbar.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaskbarPins {
    pub edge: bool,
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

/// The tiles next to the browser: only everyday tools. Windows itself also pins ads for apps that are
/// not installed (WhatsApp, Adobe Express, LinkedIn, ...) and brings back removed ones as tiles.
const START_APPS: [&str; 7] = [
    "Microsoft.WindowsStore_8wekyb3d8bbwe!App",
    "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel",
    "Microsoft.Windows.Photos_8wekyb3d8bbwe!App",
    "Microsoft.Paint_8wekyb3d8bbwe!App",
    "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App",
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

/// The pin list was only needed once and is deleted with the other files.
pub fn forget_taskbar_file() {
    delete_reg_value(HKEY_CURRENT_USER, LAYOUT_POLICY_KEY, "StartLayoutFile");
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
    fn desktop_shortcuts_find_the_right_app() {
        let menu: Vec<_> = [
            "EarTrumpet",
            "EA",
            "Uninstall Steam",
            "Steam",
            "Node.js command prompt",
            "Node.js",
            "Blender 5.1",
            "LibreOffice Writer",
            "LibreOffice",
            "VLC media player skinned",
            "VLC media player",
            "Claude",
        ]
        .map(|n| (n.to_string(), ()))
        .into();
        let cat = CatalogBundle::load().unwrap();
        let pick = |id: &str| {
            let app = cat.software.iter().find(|s| s.id == id).unwrap();
            pick_entry(&shortcut_names(app), &menu).map(|(n, _)| n.as_str())
        };
        for (id, name) in [
            ("ea-app", "EA"),
            ("steam", "Steam"),
            ("nodejs-lts", "Node.js"),
            ("blender", "Blender 5.1"),
            ("libreoffice", "LibreOffice"),
            ("vlc", "VLC media player"),
            ("claude-desktop", "Claude"),
        ] {
            assert_eq!(pick(id), Some(name));
        }
        // No window of their own, or not installed: no shortcut
        for id in ["vcredist-x64", "claude-code", "codex-cli", "discord"] {
            assert_eq!(pick(id), None, "{id}");
        }
        assert_eq!(
            pick_entry(&["Uninstall Steam".into()], &[("X".into(), ())]),
            None
        );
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
            browsers: Vec::new(),
        });
        assert!(xml.contains("MSEdge") && !xml.contains("WindowsStore"));
    }

    #[test]
    fn start_menu_tiles_have_the_browser_first_and_no_ads() {
        let json = start_pins_json(
            &[r"C:\Start Menu\Firefox.lnk".into()],
            Some(Path::new(r"C:\Users\Ana\File Explorer.lnk")),
        );
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        let pins = v["pinnedList"].as_array().unwrap();
        assert_eq!(pins.len(), START_APPS.len() + 2);
        assert_eq!(pins[0]["desktopAppLink"], r"C:\Start Menu\Firefox.lnk");
        assert_eq!(
            pins.last().unwrap()["desktopAppLink"],
            r"C:\Users\Ana\File Explorer.lnk"
        );
        for ad in ["Solitaire", "WhatsApp", "Adobe", "LinkedIn", "%"] {
            assert!(!json.contains(ad), "{ad}");
        }
    }

    #[test]
    fn default_browser_page_opens_the_right_settings() {
        assert_eq!(default_browser_page("vlc"), "ms-settings:defaultapps");
        assert!(default_browser_page("firefox").starts_with("ms-settings:defaultapps"));
        assert_eq!(percent_encode("Google Chrome"), "Google%20Chrome");
    }
}
