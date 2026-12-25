//! Bootstick does not stay on the new PC. Once everything is installed, what it knows about this PC
//! moves to the stick and its files are deleted. "Bootstick Setup" on the stick uses that record to
//! add apps or change settings later; it then runs from the stick and copies nothing back.

use std::io;
use std::path::{Path, PathBuf};

use bootstick_core::system::registry::read_hklm_string;
use bootstick_core::system::{clear_readonly_recursive, to_wide_z};
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_DELAY_UNTIL_REBOOT};

use crate::tasks::desktop;
use crate::tasks::registry::UNDO_SCRIPT_NAME;

const CONFIG: &str = "bootstick-config.json";
pub const REPORT: &str = "Setup_Report.txt";
/// Everything worth keeping. None of it contains a password.
const RECORD: [&str; 4] = [CONFIG, "state.json", REPORT, UNDO_SCRIPT_NAME];

/// Windows creates this ID once per installation, so two PCs never share a record.
fn pc_id() -> Option<String> {
    read_hklm_string(r"SOFTWARE\Microsoft\Cryptography", "MachineGuid")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
}

/// Folder for this PC below `\bootstick` of the stick.
fn record_dir(usb_bootstick_dir: &Path) -> Option<PathBuf> {
    pc_id().map(|id| usb_bootstick_dir.join("pcs").join(id))
}

/// Report on the stick, if this PC has a record there.
pub fn report_on_stick(usb_bootstick_dir: Option<&Path>) -> Option<PathBuf> {
    record_dir(usb_bootstick_dir?)
        .map(|d| d.join(REPORT))
        .filter(|p| p.is_file())
}

/// Saved setup of this PC, if the program was opened from the main folder of its stick.
pub fn config_next_to_program() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let config = record_dir(&exe.parent()?.join("bootstick"))?.join(CONFIG);
    config.is_file().then_some(config)
}

fn save_record(work_dir: &Path, dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    for name in RECORD {
        let (from, to) = (work_dir.join(name), dir.join(name));
        if from.is_file() {
            std::fs::copy(from, &to)?;
            // The stick may be unplugged right afterwards.
            std::fs::File::options().write(true).open(&to)?.sync_all()?;
        }
    }
    Ok(())
}

/// Files of a folder, then the folders from the inside out, then the folder itself.
fn contents(dir: &Path, out: &mut Vec<PathBuf>) {
    let (dirs, files): (Vec<_>, Vec<_>) = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .partition(|e| e.file_type().is_ok_and(|t| t.is_dir()));
    out.extend(files.into_iter().map(|e| e.path()));
    for d in dirs {
        contents(&d.path(), out);
    }
    out.push(dir.to_path_buf());
}

/// Windows deletes the files with the next restart, when nothing uses them anymore.
fn delete_with_next_restart(dir: &Path) {
    let mut all = Vec::new();
    contents(dir, &mut all);
    for p in all {
        let wide = to_wide_z(&p);
        // SAFETY: `wide` is NUL-terminated and outlives the call; no target means "delete".
        let _ = unsafe {
            MoveFileExW(
                PCWSTR(wide.as_ptr()),
                PCWSTR::null(),
                MOVEFILE_DELAY_UNTIL_REBOOT,
            )
        };
    }
}

/// Deletes everything below `dir` that is not in use.
fn delete_contents(dir: &Path) {
    clear_readonly_recursive(dir);
    let mut all = Vec::new();
    contents(dir, &mut all);
    for p in all {
        let _ = if p.is_dir() {
            std::fs::remove_dir(p)
        } else {
            std::fs::remove_file(p)
        };
    }
}

/// Saves the record and makes sure Bootstick is gone after the next restart, even if the window is
/// never closed. Returns whether the record is on the stick.
pub fn prepare(work_dir: &Path, usb_bootstick_dir: Option<&Path>) -> bool {
    let saved = usb_bootstick_dir
        .and_then(record_dir)
        .is_some_and(|d| save_record(work_dir, &d).is_ok());
    desktop::remove_start_menu_entry();
    delete_with_next_restart(work_dir);
    saved
}

/// Last step before the program ends. Only the running program itself stays until the next restart.
pub fn finish(work_dir: &Path) {
    desktop::forget_taskbar_file();
    delete_contents(work_dir);
    delete_with_next_restart(work_dir);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_record_moves_to_the_stick_and_the_folder_is_emptied() {
        let base = std::env::temp_dir().join(format!("bootstick_leave_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (work, stick) = (base.join("work"), base.join("stick"));
        std::fs::create_dir_all(work.join("pcs").join("old")).unwrap();
        for f in RECORD
            .iter()
            .chain(&["agent_gui.log", r"pcs\old\state.json"])
        {
            std::fs::write(work.join(f), f).unwrap();
        }
        let dir = record_dir(&stick).expect("every Windows has an ID");
        save_record(&work, &dir).unwrap();
        let mut names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        let mut wanted = RECORD.to_vec();
        wanted.sort();
        assert_eq!(names, wanted);
        assert!(report_on_stick(Some(&stick)).is_some());
        assert!(report_on_stick(Some(&work)).is_none());

        // A file in use stays, everything else goes.
        let open = std::fs::File::open(work.join(CONFIG)).unwrap();
        let mut order = Vec::new();
        contents(&work, &mut order);
        assert_eq!(order.last(), Some(&work), "folders come after their files");
        drop(open);
        delete_contents(&work);
        assert!(!work.exists() && dir.join(CONFIG).is_file());
        let _ = std::fs::remove_dir_all(&base);
    }
}
