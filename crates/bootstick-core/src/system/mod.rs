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

#[cfg(windows)]
fn read_hkcu_reg_sz(subkey: &str, value_name: &str) -> Option<String> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, REG_SZ,
        REG_VALUE_TYPE,
    };

    let mut key_w: Vec<u16> = subkey.encode_utf16().collect();
    key_w.push(0);
    let mut val_w: Vec<u16> = value_name.encode_utf16().collect();
    val_w.push(0);

    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(key_w.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return None;
        }
        let mut reg_type = REG_VALUE_TYPE::default();
        let mut byte_len = 0u32;
        let query_ok = RegQueryValueExW(
            hkey,
            PCWSTR(val_w.as_ptr()),
            None,
            Some(&mut reg_type),
            None,
            Some(&mut byte_len),
        )
        .is_ok();
        let result = if query_ok && reg_type == REG_SZ && byte_len >= 2 {
            let mut raw = vec![0u8; byte_len as usize];
            if RegQueryValueExW(
                hkey,
                PCWSTR(val_w.as_ptr()),
                None,
                Some(&mut reg_type),
                Some(raw.as_mut_ptr()),
                Some(&mut byte_len),
            )
            .is_ok()
            {
                let units: Vec<u16> = raw[..byte_len as usize]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&c| u16::from_le_bytes(c))
                    .collect();
                utf16_z_to_string(&units)
            } else {
                None
            }
        } else {
            None
        };
        let _ = RegCloseKey(hkey);
        result
    }
}

#[cfg(windows)]
fn detect_primary_input_locale() -> Option<String> {
    use windows::Win32::Globalization::GetUserDefaultLCID;

    let preload = read_hkcu_reg_sz(r"Keyboard Layout\Preload", "1")?;
    let substitute = read_hkcu_reg_sz(r"Keyboard Layout\Substitutes", &preload);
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
    fn detect_system_locale_defaults_returns_valid_values() {
        let d = detect_system_locale_defaults();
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
}
