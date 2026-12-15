pub mod process;
pub mod ps;
pub mod registry;
pub mod wmi_helper;

pub use process::{run_with_timeout, ProcessOutcome};

use std::ffi::OsStr;
use std::os::windows::{ffi::OsStrExt, process::CommandExt};
use std::path::{Path, PathBuf};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, HANDLE, HWND, STILL_ACTIVE};
use windows::Win32::Globalization::{
    GetUserDefaultLCID, GetUserDefaultLocaleName, GetUserDefaultUILanguage, LCIDToLocaleName,
};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::Storage::FileSystem::GetLogicalDrives;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetExitCodeProcess, OpenProcess, OpenProcessToken,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::System::Time::{GetDynamicTimeZoneInformation, DYNAMIC_TIME_ZONE_INFORMATION};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, SHGetKnownFolderPath, ShellExecuteW, KF_FLAG_DEFAULT,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::error::{BootstickError, Result};

pub struct OwnedHandle(pub HANDLE);
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0 .0.is_null() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

pub struct TempGuard(pub PathBuf);
impl Drop for TempGuard {
    fn drop(&mut self) {
        if self.0.is_dir() {
            let _ = std::fs::remove_dir_all(&self.0);
        } else {
            let _ = std::fs::remove_file(&self.0);
        }
    }
}

pub fn to_wide_z(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(std::iter::once(0)).collect()
}

pub fn utf16_le_to_u16(raw: &[u8]) -> Vec<u16> {
    raw.as_chunks::<2>()
        .0
        .iter()
        .map(|&c| u16::from_le_bytes(c))
        .collect()
}

pub fn utf16_z_to_string(buf: &[u16]) -> Option<String> {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let s = String::from_utf16_lossy(&buf[..len]).trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// Reads a UTF-16LE (BOM) or UTF-8 file; returns `(text, is_utf16le)`.
pub fn read_text_auto(path: &Path) -> Option<(String, bool)> {
    let bytes = std::fs::read(path).ok()?;
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        Some((String::from_utf16(&utf16_le_to_u16(rest)).ok()?, true))
    } else {
        Some((
            std::str::from_utf8(bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes))
                .ok()?
                .into(),
            false,
        ))
    }
}

/// Renders the 32x32 RGBA USB window icon using `[bg, border, metal, pin, body, led]`.
pub fn render_usb_icon_rgba(c: [[u8; 4]; 6]) -> Vec<u8> {
    let mut rgba = vec![0u8; 32 * 32 * 4];
    for y in 0..32u32 {
        for x in 0..32u32 {
            let (dx, dy) = (
                if x < 5 { 5 - x } else { x.saturating_sub(26) },
                if y < 5 { 5 - y } else { y.saturating_sub(26) },
            );
            let d2 = dx * dx + dy * dy;
            let col = if (4..11).contains(&y) && (11..21).contains(&x) {
                if (6..=7).contains(&y) && matches!(x, 13 | 14 | 17 | 18) {
                    c[3]
                } else {
                    c[2]
                }
            } else if (11..27).contains(&y)
                && (8..24).contains(&x)
                && !((y == 11 || y == 26) && (x == 8 || x == 23))
            {
                if (14..=17).contains(&x) && (17..=20).contains(&y) {
                    c[5]
                } else if x == 8 || x == 23 || y == 11 || y == 26 {
                    c[1]
                } else {
                    c[4]
                }
            } else if d2 <= 25 {
                if x == 0 || y == 0 || x == 31 || y == 31 || d2 >= 18 {
                    c[1]
                } else {
                    c[0]
                }
            } else {
                continue;
            };
            let i = ((y * 32 + x) * 4) as usize;
            rgba[i..i + 4].copy_from_slice(&col);
        }
    }
    rgba
}

/// Quotes one argument per Win32 `CommandLineToArgvW` rules.
pub fn quote_win32_arg(arg: &str) -> String {
    if arg.is_empty() {
        return "\"\"".into();
    }
    if !arg
        .chars()
        .any(|c| matches!(c, ' ' | '\t' | '\n' | '\x0b' | '"'))
    {
        return arg.into();
    }
    let (mut out, mut bs) = (String::with_capacity(arg.len() + 2), 0usize);
    out.push('"');
    for ch in arg.chars() {
        match ch {
            '\\' => bs += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', bs * 2 + 1));
                out.push('"');
                bs = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', bs));
                out.push(ch);
                bs = 0;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', bs * 2));
    out.push('"');
    out
}

pub fn is_process_alive(pid: u32) -> bool {
    if pid == std::process::id() {
        return true;
    }
    if pid == 0 {
        return false;
    }
    unsafe {
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(h) => {
                let _g = OwnedHandle(h);
                let mut c = 0u32;
                GetExitCodeProcess(h, &mut c).is_ok() && c == STILL_ACTIVE.0 as u32
            }
            Err(e) => e.code() == ERROR_ACCESS_DENIED.to_hresult(),
        }
    }
}

pub fn dir_size_bytes(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|e| {
                    let ft = e.file_type().ok()?;
                    if ft.is_dir() {
                        Some(dir_size_bytes(&e.path()))
                    } else if ft.is_file() {
                        e.metadata().ok().map(|m| m.len())
                    } else {
                        None
                    }
                })
                .fold(0u64, u64::saturating_add)
        })
        .unwrap_or(0)
}

#[allow(clippy::permissions_set_readonly_false)]
pub fn clear_readonly_recursive(path: &Path) {
    let Ok(meta) = std::fs::metadata(path) else {
        return;
    };
    let mut p = meta.permissions();
    if p.readonly() {
        p.set_readonly(false);
        let _ = std::fs::set_permissions(path, p);
    }
    if meta.is_dir() {
        if let Ok(entries) = std::fs::read_dir(path) {
            for e in entries.flatten() {
                clear_readonly_recursive(&e.path());
            }
        }
    }
}

pub fn find_winget_candidates() -> Vec<PathBuf> {
    let mut out = vec![PathBuf::from("winget.exe")];
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let alias = PathBuf::from(local).join(r"Microsoft\WindowsApps\winget.exe");
        if alias.is_file() {
            out.push(alias);
        }
    }
    out
}

pub fn is_elevated() -> bool {
    unsafe {
        let mut tok = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).is_err() {
            return false;
        }
        let (_g, mut elev, mut len) = (OwnedHandle(tok), TOKEN_ELEVATION::default(), 0u32);
        GetTokenInformation(
            tok,
            TokenElevation,
            Some(&mut elev as *mut _ as *mut _),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
        .is_ok()
            && elev.TokenIsElevated != 0
    }
}

pub fn relaunch_elevated(args: &[String]) -> Result<()> {
    let exe = to_wide_z(std::env::current_exe()?);
    let params = args
        .iter()
        .map(|a| quote_win32_arg(a))
        .collect::<Vec<_>>()
        .join(" ");
    let pw = to_wide_z(&params);
    let res = unsafe {
        ShellExecuteW(
            HWND::default(),
            w!("runas"),
            PCWSTR(exe.as_ptr()),
            if params.is_empty() {
                PCWSTR::null()
            } else {
                PCWSTR(pw.as_ptr())
            },
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (res.0 as isize) <= 32 {
        return Err(BootstickError::AdminRequired(
            "UAC prompt was cancelled or restarting as Administrator failed.".into(),
        ));
    }
    Ok(())
}

pub fn hidden_command(program: &str) -> std::process::Command {
    let mut cmd = std::process::Command::new(program);
    cmd.creation_flags(0x0800_0000);
    cmd
}

pub fn desktop_dir() -> Option<PathBuf> {
    let known = unsafe {
        SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, HANDLE::default())
            .ok()
            .and_then(|p| {
                let s = p.to_string().ok();
                CoTaskMemFree(Some(p.0 as *const _));
                s
            })
    };
    known
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var("USERPROFILE")
                .ok()
                .map(|u| PathBuf::from(u).join("Desktop"))
        })
}

pub fn logical_drives_mask() -> u32 {
    unsafe { GetLogicalDrives() }
}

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

pub fn detect_current_windows_edition_id() -> Option<String> {
    registry::read_hklm_string(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "EditionID")
}

pub fn detect_system_locale_defaults() -> SystemLocaleDefaults {
    let fb = SystemLocaleDefaults::default();
    let mut dtzi = DYNAMIC_TIME_ZONE_INFORMATION::default();
    let timezone = (unsafe { GetDynamicTimeZoneInformation(&mut dtzi) } != u32::MAX)
        .then(|| utf16_z_to_string(&dtzi.TimeZoneKeyName))
        .flatten()
        .unwrap_or(fb.timezone);
    let mut buf = [0u16; 85];
    let n = unsafe { GetUserDefaultLocaleName(&mut buf) };
    let user_locale = (n > 1)
        .then(|| utf16_z_to_string(&buf[..n as usize]))
        .flatten()
        .unwrap_or(fb.user_locale);
    let lid = unsafe { GetUserDefaultUILanguage() } as u32;
    let ui_language = (lid != 0)
        .then(|| {
            let m = unsafe { LCIDToLocaleName(lid, Some(&mut buf), 0) };
            (m > 1)
                .then(|| utf16_z_to_string(&buf[..m as usize]))
                .flatten()
        })
        .flatten()
        .unwrap_or_else(|| user_locale.clone());
    SystemLocaleDefaults {
        ui_language,
        user_locale,
        input_locale: detect_primary_input_locale().unwrap_or(fb.input_locale),
        timezone,
    }
}

fn detect_primary_input_locale() -> Option<String> {
    const P: &str = r"Control Panel\International\User Profile";
    registry::read_hkcu_multi_sz(P, "Languages")
        .and_then(|l| {
            pick_input_locale_from_profile(&registry::list_hkcu_dword_values(&format!(
                r"{P}\{}",
                l.first()?
            )))
        })
        .or_else(|| {
            let pre = registry::read_hkcu_string(r"Keyboard Layout\Preload", "1")?;
            format_input_locale(
                &pre,
                registry::read_hkcu_string(r"Keyboard Layout\Substitutes", &pre).as_deref(),
                unsafe { GetUserDefaultLCID() },
            )
        })
}

fn pick_input_locale_from_profile(values: &[(String, u32)]) -> Option<String> {
    values
        .iter()
        .filter(|(n, _)| is_input_locale_tip(n))
        .min_by_key(|(_, o)| *o)
        .map(|(n, _)| n.to_ascii_lowercase())
}

fn is_input_locale_tip(name: &str) -> bool {
    name.split_once(':').is_some_and(|(l, k)| {
        l.len() == 4 && k.len() == 8 && l.chars().chain(k.chars()).all(|c| c.is_ascii_hexdigit())
    })
}

fn format_input_locale(preload: &str, sub: Option<&str>, lcid: u32) -> Option<String> {
    let hex8 = |s: &str| {
        let t = s.trim().to_ascii_lowercase();
        (t.len() == 8 && t.chars().all(|c| c.is_ascii_hexdigit())).then_some(t)
    };
    let pre = hex8(preload)?;
    let lay = sub.and_then(hex8).unwrap_or_else(|| pre.clone());
    let lang = if &pre[4..8] != "0000" {
        pre[4..8].into()
    } else if (lcid & 0xFFFF) != 0 {
        format!("{:04x}", lcid & 0xFFFF)
    } else {
        return None;
    };
    Some(format!("{lang}:{lay}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_queries_and_locale_and_win32_quoting_work() {
        assert!(
            desktop_dir().unwrap().is_dir()
                && !detect_current_windows_edition_id()
                    .unwrap()
                    .trim()
                    .is_empty()
        );
        let d = detect_system_locale_defaults();
        assert!(
            is_input_locale_tip(&d.input_locale)
                && !d.timezone.is_empty()
                && !d.user_locale.is_empty()
                && !d.ui_language.is_empty()
        );
        assert_eq!(
            format_input_locale("00000807", None, 0x0807).as_deref(),
            Some("0807:00000807")
        );
        assert_eq!(
            format_input_locale("00000C07", Some("00000407"), 0x0c07).as_deref(),
            Some("0c07:00000407")
        );
        assert_eq!(format_input_locale("invalid", None, 0x0409), None);
        assert_eq!(
            pick_input_locale_from_profile(&[
                ("CachedLanguageName".into(), 0),
                ("0807:00000807".into(), 1)
            ])
            .as_deref(),
            Some("0807:00000807")
        );
        assert_eq!(
            pick_input_locale_from_profile(&[
                ("0407:00000407".into(), 2),
                ("100C:0000100C".into(), 1)
            ])
            .as_deref(),
            Some("100c:0000100c")
        );
        assert_eq!(
            pick_input_locale_from_profile(&[(
                "0411:{03B5835F-F03C-411B-9CE2-AA23E1171E36}".into(),
                1
            )]),
            None
        );
        for (a, q) in [
            ("", "\"\""),
            ("--flag", "--flag"),
            ("a b", "\"a b\""),
            (r"C:\My Dir\", r#""C:\My Dir\\""#),
            (r#"say "hi""#, r#""say \"hi\"""#),
            ("a\tb", "\"a\tb\""),
        ] {
            assert_eq!(quote_win32_arg(a), q);
        }
    }
}
