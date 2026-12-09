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

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn desktop_dir_resolves_to_an_existing_folder() {
        let desktop = desktop_dir().expect("desktop folder must resolve on Windows");
        assert!(desktop.is_dir(), "{}", desktop.display());
    }
}
