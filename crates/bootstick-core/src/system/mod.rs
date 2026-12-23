//! Windows OS integration helpers: elevation, hidden subprocess execution, registry/WMI
//! wrappers, UTF-16 conversions, locale/timezone detection, and RAII guards.

pub mod power;
pub mod process;
pub mod ps;
pub mod registry;
pub mod wifi;
pub mod wmi_helper;

pub use power::KeepAwake;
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

/// RAII wrapper around a Win32 `HANDLE` that closes it automatically on drop if valid.
pub struct OwnedHandle(pub HANDLE);
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0 .0.is_null() {
            // SAFETY: `self.0` is an owned, non-null, valid Win32 handle transferred to
            // `OwnedHandle` and closed once here on drop.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

/// RAII guard that removes a temporary file or directory tree when dropped.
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

/// Encodes an OS string as a NUL-terminated UTF-16 buffer for Win32 `*W` APIs.
pub fn to_wide_z(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(std::iter::once(0)).collect()
}

/// Decodes little-endian UTF-16 bytes into `u16` code units (dropping any trailing odd byte).
pub fn utf16_le_to_u16(raw: &[u8]) -> Vec<u16> {
    raw.as_chunks::<2>()
        .0
        .iter()
        .map(|&c| u16::from_le_bytes(c))
        .collect()
}

/// Converts a NUL-terminated UTF-16 slice into a trimmed non-empty `String`.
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

/// Renders the RGBA USB app icon at `size` x `size` pixels using `[bg, border, metal, pin, body, led]`.
/// Shapes are defined on a 32-unit grid and anti-aliased (8x8 samples per pixel).
pub fn render_usb_icon_rgba(size: u32, c: [[u8; 4]; 6]) -> Vec<u8> {
    const N: u32 = 8;
    // Signed distance to a rounded rectangle given by its center, half size, and corner radius.
    let dist = |x: f32, y: f32, (cx, cy, hw, hh, r): (f32, f32, f32, f32, f32)| {
        let (dx, dy) = ((x - cx).abs() - hw + r, (y - cy).abs() - hh + r);
        dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r
    };
    let color_at = |x: f32, y: f32| {
        let pin = |cx| dist(x, y, (cx, 7.6, 1.1, 1.1, 0.3)) <= 0.0;
        let body = dist(x, y, (16.0, 19.2, 7.6, 8.0, 2.4));
        let tile = dist(x, y, (16.0, 16.0, 16.0, 16.0, 6.5));
        if body <= 0.0 {
            if (x - 16.0).hypot(y - 19.2) <= 2.3 {
                Some(c[5])
            } else if body > -1.3 {
                Some(c[1])
            } else {
                Some(c[4])
            }
        } else if dist(x, y, (16.0, 8.4, 5.0, 4.6, 0.9)) <= 0.0 {
            Some(if pin(13.7) || pin(18.3) { c[3] } else { c[2] })
        } else if tile <= 0.0 {
            Some(if tile > -1.3 { c[1] } else { c[0] })
        } else {
            None
        }
    };
    let scale = 32.0 / (size * N) as f32;
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (mut sum, mut hits) = ([0u32; 3], 0u32);
            for i in 0..N * N {
                let (sx, sy) = (x * N + i % N, y * N + i / N);
                if let Some(col) = color_at((sx as f32 + 0.5) * scale, (sy as f32 + 0.5) * scale) {
                    hits += 1;
                    for (s, v) in sum.iter_mut().zip(col) {
                        *s += u32::from(v);
                    }
                }
            }
            rgba.extend(sum.map(|s| (s / hits.max(1)) as u8));
            rgba.push((hits * 255 / (N * N)) as u8);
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

/// Returns `true` if a Windows process with the given `pid` is currently running.
/// Treats `ERROR_ACCESS_DENIED` (e.g. an elevated process queried from a standard token) as alive.
pub fn is_process_alive(pid: u32) -> bool {
    if pid == std::process::id() {
        return true;
    }
    if pid == 0 {
        return false;
    }
    // SAFETY: `OpenProcess` is safe for any PID; on success, `OwnedHandle` ensures the handle
    // is closed, and `c` is a valid stack-local out-pointer for `GetExitCodeProcess`.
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

/// Recursively computes the total size in bytes of all regular files under `dir`.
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

/// Best-effort recursive removal of the Windows read-only attribute so copied ISO files
/// can be overwritten or cleaned up cleanly.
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

/// Returns candidate executable paths for `winget.exe` (`PATH` lookup plus the per-user
/// `WindowsApps` app execution alias when present).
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

/// Returns `true` if the current process is running with elevated Administrator privileges.
pub fn is_elevated() -> bool {
    // SAFETY: `GetCurrentProcess` returns a pseudo-handle; `OpenProcessToken` initializes `tok`
    // (closed via `OwnedHandle`), and `GetTokenInformation` receives a valid pointer and exact
    // byte size for `TOKEN_ELEVATION`.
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

/// Relaunches the current executable with UAC elevation (`runas`).
pub fn relaunch_elevated(args: &[String]) -> Result<()> {
    let exe = to_wide_z(std::env::current_exe()?);
    let params = args
        .iter()
        .map(|a| quote_win32_arg(a))
        .collect::<Vec<_>>()
        .join(" ");
    let pw = to_wide_z(&params);
    // SAFETY: `exe` and `pw` are NUL-terminated UTF-16 buffers that remain alive across the
    // `ShellExecuteW` call; `"runas"` is a static wide string literal.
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

/// Opens an `ms-settings:…` page or another address with the app Windows uses for it.
pub fn open_uri(uri: &str) -> bool {
    let wide = to_wide_z(uri);
    // SAFETY: `wide` is a NUL-terminated UTF-16 buffer that outlives the call.
    let res = unsafe {
        ShellExecuteW(
            HWND::default(),
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    res.0 as isize > 32
}

/// Helper to run a Windows command without flashing a console window (`CREATE_NO_WINDOW`).
pub fn hidden_command(program: &str) -> std::process::Command {
    let mut cmd = std::process::Command::new(program);
    cmd.creation_flags(0x0800_0000);
    cmd
}

/// The current user's real Desktop folder.
///
/// `%USERPROFILE%\Desktop` is wrong when the Desktop is redirected (OneDrive backup, folder
/// redirection) — the Known Folder API returns the actual location. Falls back to
/// `%USERPROFILE%\Desktop` if the API is unavailable.
pub fn desktop_dir() -> Option<PathBuf> {
    // SAFETY: `SHGetKnownFolderPath` allocates a COM-owned UTF-16 string on success; we convert
    // it to a Rust `String` and free the buffer immediately with `CoTaskMemFree`.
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

/// Returns the current Windows logical drives bitmask (`GetLogicalDrives()`).
/// Runs in microseconds with zero subprocess overhead — ideal for detecting USB plug/unplug events.
pub fn logical_drives_mask() -> u32 {
    // SAFETY: `GetLogicalDrives` takes no arguments and has no safety preconditions.
    unsafe { GetLogicalDrives() }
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
    registry::read_hklm_string(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "EditionID")
}

/// Detects the current PC's canonical Windows timezone (`GetDynamicTimeZoneInformation`),
/// user locale, UI language, and primary keyboard layout (`User Profile`, falling back to
/// `HKCU\Keyboard Layout\Preload\1`).
pub fn detect_system_locale_defaults() -> SystemLocaleDefaults {
    let fb = SystemLocaleDefaults::default();
    let mut dtzi = DYNAMIC_TIME_ZONE_INFORMATION::default();
    // SAFETY: `dtzi` is a stack-local out-parameter valid for `GetDynamicTimeZoneInformation`.
    // `TIME_ZONE_ID_INVALID` is `u32::MAX`.
    let tz_res = unsafe { GetDynamicTimeZoneInformation(&mut dtzi) };
    let timezone = (tz_res != u32::MAX)
        .then(|| utf16_z_to_string(&dtzi.TimeZoneKeyName))
        .flatten()
        .unwrap_or(fb.timezone);
    let mut buf = [0u16; 85];
    // SAFETY: `buf` is a writable `LOCALE_NAME_MAX_LENGTH` (85) UTF-16 slice; Win32 bounds-checks
    // writes to `buf.len()` and returns the number of code units written including NUL.
    let n = unsafe { GetUserDefaultLocaleName(&mut buf) };
    let user_locale = (n > 1)
        .then(|| utf16_z_to_string(&buf[..n as usize]))
        .flatten()
        .unwrap_or(fb.user_locale);
    // SAFETY: `GetUserDefaultUILanguage` takes no arguments and has no safety preconditions.
    let lid = unsafe { GetUserDefaultUILanguage() } as u32;
    let ui_language = (lid != 0)
        .then(|| {
            // SAFETY: `buf` is a writable 85-element UTF-16 slice; Win32 bounds-checks writes
            // against the slice length.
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

/// Primary keyboard layout of the current user. Windows' own language list
/// (`Control Panel\International\User Profile`, the order shown in Settings > Time & language)
/// is authoritative; `Keyboard Layout\Preload\1` can lag behind it (e.g. de-DE keyboard in
/// Preload while the first language is de-CH with the Swiss keyboard), so it is only a fallback.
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
            // SAFETY: `GetUserDefaultLCID` takes no arguments and has no safety preconditions.
            let lcid = unsafe { GetUserDefaultLCID() };
            format_input_locale(
                &pre,
                registry::read_hkcu_string(r"Keyboard Layout\Substitutes", &pre).as_deref(),
                lcid,
            )
        })
}

/// Picks the first keyboard (`<langid>:<layout>` value with the lowest order number) of a
/// language entry under `Control Panel\International\User Profile\<tag>`.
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

/// Formats `HKCU\Keyboard Layout\Preload\1` (plus optional `Substitutes` entry) into the
/// `<lang_id>:<layout_id>` string expected by Windows Unattend `<InputLocale>`.
fn format_input_locale(preload: &str, sub: Option<&str>, lcid: u32) -> Option<String> {
    let hex8 = |s: &str| {
        let t = s.trim().to_ascii_lowercase();
        (t.len() == 8 && t.chars().all(|c| c.is_ascii_hexdigit())).then_some(t)
    };
    let pre = hex8(preload)?;
    let lay = sub.and_then(hex8).unwrap_or_else(|| pre.clone());
    // Standard preload entries start with "0000" and carry the 4-hex-digit LANGID in the low half.
    // Custom/IME entries (e.g. "d0010407") still carry the LANGID in the low 4 hex digits; fall
    // back to the user's LCID if the low half is zero.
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
    fn desktop_dir_resolves_to_an_existing_folder() {
        let desktop = desktop_dir().expect("desktop folder must resolve on Windows");
        assert!(desktop.is_dir(), "{}", desktop.display());
    }

    #[test]
    fn detect_current_windows_edition_id_reads_registry() {
        let edition = detect_current_windows_edition_id()
            .expect("EditionID must be readable from HKLM on Windows");
        assert!(!edition.trim().is_empty());
    }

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
        // Austrian German uses preload 00000c07 with substitute layout 00000407.
        assert_eq!(
            format_input_locale("00000C07", Some("00000407"), 0x0c07).as_deref(),
            Some("0c07:00000407")
        );
        assert_eq!(format_input_locale("invalid", None, 0x0409), None);
    }

    #[test]
    fn picks_first_keyboard_of_language_profile() {
        assert_eq!(
            pick_input_locale_from_profile(&[
                ("CachedLanguageName".into(), 0),
                ("0807:00000807".into(), 1),
            ])
            .as_deref(),
            Some("0807:00000807")
        );
        // Several keyboards: the lowest order number wins, names are normalized to lowercase.
        assert_eq!(
            pick_input_locale_from_profile(&[
                ("0407:00000407".into(), 2),
                ("100C:0000100C".into(), 1),
            ])
            .as_deref(),
            Some("100c:0000100c")
        );
        // IME/TSF entries like "0411:{GUID}{GUID}" are ignored.
        assert_eq!(
            pick_input_locale_from_profile(&[(
                "0411:{03B5835F-F03C-411B-9CE2-AA23E1171E36}".into(),
                1,
            )]),
            None
        );
    }

    #[test]
    fn quotes_win32_command_line_arguments() {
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
