pub mod process;
pub mod ps;
pub mod registry;
pub mod wmi_helper;

pub use process::{run_with_timeout, ProcessOutcome};

use crate::error::{BootstickError, Result};

/// Returns true if the current process is running with elevated Administrator privileges.
#[cfg(windows)]
pub fn is_elevated() -> bool {
    use std::mem::size_of;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut return_len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut TOKEN_ELEVATION as *mut _),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut return_len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && elevation.TokenIsElevated != 0
    }
}

#[cfg(not(windows))]
pub fn is_elevated() -> bool {
    false
}

/// Relaunches the current executable with UAC elevation (`runas`).
#[cfg(windows)]
pub fn relaunch_elevated(args: &[String]) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let exe = std::env::current_exe()?;
    let mut exe_wide: Vec<u16> = exe.as_os_str().encode_wide().collect();
    exe_wide.push(0);

    let params = args
        .iter()
        .map(|a| {
            if a.contains(' ') {
                format!("\"{}\"", a)
            } else {
                a.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    let mut params_wide: Vec<u16> = params.encode_utf16().collect();
    params_wide.push(0);

    let result = unsafe {
        ShellExecuteW(
            HWND::default(),
            w!("runas"),
            PCWSTR(exe_wide.as_ptr()),
            if params.is_empty() {
                PCWSTR::null()
            } else {
                PCWSTR(params_wide.as_ptr())
            },
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };

    if (result.0 as isize) <= 32 {
        return Err(BootstickError::AdminRequired(
            "UAC prompt was cancelled or restarting as Administrator failed.".into(),
        ));
    }

    Ok(())
}

#[cfg(not(windows))]
pub fn relaunch_elevated(_args: &[String]) -> Result<()> {
    Err(BootstickError::AdminRequired(
        "Elevation is only supported on Windows.".into(),
    ))
}

/// Helper to run a Windows command without flashing a console window (CREATE_NO_WINDOW).
#[cfg(windows)]
pub fn hidden_command(program: &str) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut cmd = std::process::Command::new(program);
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

#[cfg(not(windows))]
pub fn hidden_command(program: &str) -> std::process::Command {
    std::process::Command::new(program)
}

/// The current user's real Desktop folder.
///
/// `%USERPROFILE%\Desktop` is wrong when the Desktop is redirected (OneDrive backup, folder
/// redirection) — the Known Folder API returns the actual location. Falls back to
/// `%USERPROFILE%\Desktop` if the API is unavailable.
pub fn desktop_dir() -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::Com::CoTaskMemFree;
        use windows::Win32::UI::Shell::{FOLDERID_Desktop, SHGetKnownFolderPath, KF_FLAG_DEFAULT};

        let known = unsafe {
            SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, HANDLE::default())
                .ok()
                .and_then(|p| {
                    let path = p.to_string().ok();
                    CoTaskMemFree(Some(p.0 as *const _));
                    path
                })
        };
        if let Some(p) = known.filter(|p| !p.is_empty()) {
            return Some(std::path::PathBuf::from(p));
        }
    }
    std::env::var("USERPROFILE")
        .ok()
        .map(|u| std::path::PathBuf::from(u).join("Desktop"))
}

/// Returns the current Windows logical drives bitmask (`GetLogicalDrives()`).
/// Runs in microseconds with zero subprocess overhead — ideal for detecting USB plug/unplug events.
#[cfg(windows)]
pub fn logical_drives_mask() -> u32 {
    use windows::Win32::Storage::FileSystem::GetLogicalDrives;
    unsafe { GetLogicalDrives() }
}

#[cfg(not(windows))]
pub fn logical_drives_mask() -> u32 {
    0
}

/// Locale, keyboard layout, and canonical Windows timezone detected from the current PC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemLocaleDefaults {
    pub ui_language: String,
    pub user_locale: String,
    pub input_locale: String,
    pub timezone: String,
}

impl Default for SystemLocaleDefaults {
    fn default() -> Self {
        Self {
            ui_language: "en-US".into(),
            user_locale: "en-US".into(),
            input_locale: "0409:00000409".into(),
            timezone: "W. Europe Standard Time".into(),
        }
    }
}

/// Detects the canonical Windows `EditionID` of the running host PC from the registry
/// (e.g. `"Professional"`, `"Core"`, `"Education"`), used to pre-select the matching Windows 11
/// edition in Step 1 when reinstalling this PC.
pub fn detect_current_windows_edition_id() -> Option<String> {
    #[cfg(windows)]
    {
        registry::read_hklm_string(
            r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
            "EditionID",
        )
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Detects the current PC's canonical Windows timezone (`GetDynamicTimeZoneInformation`),
/// user locale, UI language, and primary keyboard layout (`HKCU\Keyboard Layout\Preload\1`).
pub fn detect_system_locale_defaults() -> SystemLocaleDefaults {
    #[cfg(windows)]
    {
        let fallback = SystemLocaleDefaults::default();
        let timezone = detect_windows_timezone_key_name().unwrap_or(fallback.timezone);
        let user_locale = detect_user_default_locale().unwrap_or(fallback.user_locale);
        let ui_language = detect_user_ui_language().unwrap_or_else(|| user_locale.clone());
        let input_locale = detect_primary_input_locale().unwrap_or(fallback.input_locale);
        SystemLocaleDefaults {
            ui_language,
            user_locale,
            input_locale,
            timezone,
        }
    }
    #[cfg(not(windows))]
    {
        SystemLocaleDefaults::default()
    }
}

#[cfg(windows)]
fn utf16_z_to_string(buf: &[u16]) -> Option<String> {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let s = String::from_utf16_lossy(&buf[..len]).trim().to_string();
    (!s.is_empty()).then_some(s)
}

#[cfg(windows)]
fn detect_windows_timezone_key_name() -> Option<String> {
    use windows::Win32::System::Time::{
        GetDynamicTimeZoneInformation, DYNAMIC_TIME_ZONE_INFORMATION,
    };

    let mut dtzi = DYNAMIC_TIME_ZONE_INFORMATION::default();
    let res = unsafe { GetDynamicTimeZoneInformation(&mut dtzi) };
    // TIME_ZONE_ID_INVALID == u32::MAX
    if res == u32::MAX {
        return None;
    }
    utf16_z_to_string(&dtzi.TimeZoneKeyName)
}

#[cfg(windows)]
fn detect_user_default_locale() -> Option<String> {
    use windows::Win32::Globalization::GetUserDefaultLocaleName;

    let mut buf = [0u16; 85];
    let len = unsafe { GetUserDefaultLocaleName(&mut buf) };
    if len <= 1 {
        return None;
    }
    utf16_z_to_string(&buf[..len as usize])
}

#[cfg(windows)]
fn detect_user_ui_language() -> Option<String> {
    use windows::Win32::Globalization::{GetUserDefaultUILanguage, LCIDToLocaleName};

    let lang_id = unsafe { GetUserDefaultUILanguage() } as u32;
    if lang_id == 0 {
        return None;
    }
    let mut buf = [0u16; 85];
    let len = unsafe { LCIDToLocaleName(lang_id, Some(&mut buf), 0) };
    if len <= 1 {
        return None;
    }
    utf16_z_to_string(&buf[..len as usize])
}

/// Primary keyboard layout of the current user. Windows' own language list
/// (`Control Panel\International\User Profile`, the order shown in Settings > Time & language)
/// is authoritative; `Keyboard Layout\Preload\1` can lag behind it (e.g. de-DE keyboard in
/// Preload while the first language is de-CH with the Swiss keyboard), so it is only a fallback.
#[cfg(windows)]
fn detect_primary_input_locale() -> Option<String> {
    detect_input_locale_from_language_list().or_else(detect_input_locale_from_preload)
}

#[cfg(windows)]
fn detect_input_locale_from_language_list() -> Option<String> {
    const PROFILE: &str = r"Control Panel\International\User Profile";
    let languages = registry::read_hkcu_multi_sz(PROFILE, "Languages")?;
    let first = languages.first()?;
    let values = registry::list_hkcu_dword_values(&format!(r"{PROFILE}\{first}"));
    pick_input_locale_from_profile(&values)
}

/// Picks the first keyboard (`<langid>:<layout>` value with the lowest order number) of a
/// language entry under `Control Panel\International\User Profile\<tag>`.
fn pick_input_locale_from_profile(values: &[(String, u32)]) -> Option<String> {
    values
        .iter()
        .filter(|(name, _)| is_input_locale_tip(name))
        .min_by_key(|(_, order)| *order)
        .map(|(name, _)| name.to_ascii_lowercase())
}

fn is_input_locale_tip(name: &str) -> bool {
    let Some((lang, layout)) = name.split_once(':') else {
        return false;
    };
    lang.len() == 4
        && layout.len() == 8
        && lang.chars().chain(layout.chars()).all(|c| c.is_ascii_hexdigit())
}

#[cfg(windows)]
fn detect_input_locale_from_preload() -> Option<String> {
    use windows::Win32::Globalization::GetUserDefaultLCID;

    let preload = registry::read_hkcu_string(r"Keyboard Layout\Preload", "1")?;
    let substitute = registry::read_hkcu_string(r"Keyboard Layout\Substitutes", &preload);
    let lcid = unsafe { GetUserDefaultLCID() };
    format_input_locale(&preload, substitute.as_deref(), lcid)
}

/// Formats `HKCU\Keyboard Layout\Preload\1` (plus optional `Substitutes` entry) into the
/// `<lang_id>:<layout_id>` string expected by Windows Unattend `<InputLocale>`.
fn format_input_locale(preload: &str, substitute: Option<&str>, user_lcid: u32) -> Option<String> {
    let preload = preload.trim().to_ascii_lowercase();
    if preload.len() != 8 || !preload.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }

    let layout = match substitute.map(|s| s.trim().to_ascii_lowercase()) {
        Some(sub) if sub.len() == 8 && sub.chars().all(|c| c.is_ascii_hexdigit()) => sub,
        _ => preload.clone(),
    };

    // Standard preload entries start with "0000" and carry the 4-hex-digit LANGID in the low half.
    // Custom/IME entries (e.g. "d0010407") still carry the LANGID in the low 4 hex digits; fall
    // back to the user's LCID if the low half is zero.
    let low = &preload[4..8];
    let lang_id = if low != "0000" {
        low.to_string()
    } else if (user_lcid & 0xFFFF) != 0 {
        format!("{:04x}", user_lcid & 0xFFFF)
    } else {
        return None;
    };

    Some(format!("{lang_id}:{layout}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn desktop_dir_resolves_to_an_existing_folder() {
        let desktop = desktop_dir().expect("desktop folder must resolve on Windows");
        assert!(desktop.is_dir(), "{}", desktop.display());
    }

    #[cfg(windows)]
    #[test]
    fn detect_current_windows_edition_id_reads_registry() {
        let edition = detect_current_windows_edition_id()
            .expect("EditionID must be readable from HKLM on Windows");
        assert!(!edition.trim().is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn detect_system_locale_defaults_returns_valid_values() {
        let d = detect_system_locale_defaults();
        assert!(
            is_input_locale_tip(&d.input_locale),
            "unexpected input locale {}",
            d.input_locale
        );
        assert!(!d.timezone.is_empty());
        assert!(!d.user_locale.is_empty());
        assert!(!d.ui_language.is_empty());
        assert!(d.input_locale.contains(':'), "got {}", d.input_locale);
    }

    #[test]
    fn formats_keyboard_preload_and_substitute_into_input_locale() {
        assert_eq!(
            format_input_locale("00000807", None, 0x0807).as_deref(),
            Some("0807:00000807")
        );
        // Austrian German uses preload 00000c07 with substitute layout 00000407
        assert_eq!(
            format_input_locale("00000C07", Some("00000407"), 0x0c07).as_deref(),
            Some("0c07:00000407")
        );
        assert_eq!(format_input_locale("invalid", None, 0x0409), None);
    }

    #[test]
    fn picks_first_keyboard_of_language_profile() {
        let values = vec![
            ("CachedLanguageName".to_string(), 0),
            ("0807:00000807".to_string(), 1),
        ];
        assert_eq!(
            pick_input_locale_from_profile(&values).as_deref(),
            Some("0807:00000807")
        );
        // Several keyboards: the lowest order number wins, names are normalized to lowercase
        let values = vec![
            ("0407:00000407".to_string(), 2),
            ("100C:0000100C".to_string(), 1),
        ];
        assert_eq!(
            pick_input_locale_from_profile(&values).as_deref(),
            Some("100c:0000100c")
        );
        // IME/TSF entries like "0411:{GUID}{GUID}" are ignored
        let values = vec![("0411:{03B5835F-F03C-411B-9CE2-AA23E1171E36}".to_string(), 1)];
        assert_eq!(pick_input_locale_from_profile(&values), None);
    }
}
