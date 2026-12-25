//! Keeps newly installed apps from starting while the setup still runs.
//!
//! At the first sign-in, Windows only starts the "starts with Windows" apps after about two minutes.
//! Apps that were installed until then would open on top of the setup, and some ask for permissions.
//! Their new entries are switched off like in Task Manager and switched on again afterwards.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use bootstick_core::system::registry::{
    delete_reg_value, list_value_names, read_reg_raw, write_reg_raw,
};
use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_BINARY};

/// Windows has started its apps by then, counted from the start of the setup.
const WINDOWS_STARTS_APPS_WITHIN: Duration = Duration::from_secs(240);

/// "Off" (3) plus a time of our own, so only entries that Bootstick paused are switched on again,
/// also after a crash.
const PAUSED: [u8; 12] = [3, 0, 0, 0, b'B', b'S', b'T', b'K', 0, 0, 0xD0, 0x01];

/// Start entries and the place where Windows keeps their on/off switch.
const PLACES: [(HKEY, &str, &str); 3] = [
    (
        HKEY_CURRENT_USER,
        r"Software\Microsoft\Windows\CurrentVersion\Run",
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run",
    ),
    (
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run",
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run",
    ),
    (
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Run",
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run32",
    ),
];

fn pause_new(root: HKEY, entries: &str, switches: &str, known: &BTreeSet<String>) {
    for name in list_value_names(root, entries) {
        // An existing switch is a choice of the app or the user.
        if !known.contains(&name) && read_reg_raw(root, switches, &name).is_none() {
            let _ = write_reg_raw(root, switches, &name, REG_BINARY, &PAUSED);
        }
    }
}

fn resume(root: HKEY, switches: &str) {
    for name in list_value_names(root, switches) {
        if read_reg_raw(root, switches, &name).is_some_and(|(_, data)| data == PAUSED) {
            delete_reg_value(root, switches, &name);
        }
    }
}

/// Switches every paused entry on again.
pub fn resume_all() {
    for (root, _, switches) in PLACES {
        resume(root, switches);
    }
}

/// Pauses new start entries as long as the setup runs.
pub struct Pause {
    began: Instant,
    stop: Arc<AtomicBool>,
    watcher: JoinHandle<()>,
}

impl Pause {
    pub fn start() -> Self {
        let known = PLACES.map(|(root, entries, _)| {
            list_value_names(root, entries)
                .into_iter()
                .collect::<BTreeSet<_>>()
        });
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let watcher = std::thread::spawn(move || {
            // Some apps only add themselves when they run for the first time.
            while !stopped.load(Ordering::Relaxed) {
                for ((root, entries, switches), known) in PLACES.iter().zip(&known) {
                    pause_new(*root, entries, switches, known);
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        });
        Self {
            began: Instant::now(),
            stop,
            watcher,
        }
    }

    /// Switches the entries on again as soon as Windows no longer starts them right away. Does not
    /// block; closing the window calls [`resume_all`] if that comes first.
    pub fn finish(self) {
        std::thread::spawn(move || {
            std::thread::sleep(WINDOWS_STARTS_APPS_WITHIN.saturating_sub(self.began.elapsed()));
            self.stop.store(true, Ordering::Relaxed);
            let _ = self.watcher.join();
            resume_all();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Registry::REG_SZ;

    #[test]
    fn pauses_only_new_entries_and_keeps_the_choices_of_others() {
        let base = format!(r"Software\BootstickTest\Autostart{}", std::process::id());
        let (run, switches) = (format!(r"{base}\Run"), format!(r"{base}\Approved"));
        let root = HKEY_CURRENT_USER;
        let off_by_user = [3u8, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8];
        for name in ["Old", "New", "Off"] {
            write_reg_raw(root, &run, name, REG_SZ, &[0, 0]).unwrap();
        }
        write_reg_raw(root, &switches, "Off", REG_BINARY, &off_by_user).unwrap();

        pause_new(root, &run, &switches, &BTreeSet::from(["Old".to_string()]));
        let data = |n: &str| read_reg_raw(root, &switches, n).map(|(_, d)| d);
        assert_eq!(data("Old"), None);
        assert_eq!(data("New").as_deref(), Some(&PAUSED[..]));
        assert_eq!(data("Off").as_deref(), Some(&off_by_user[..]));

        resume(root, &switches);
        assert_eq!(data("New"), None);
        assert_eq!(data("Off").as_deref(), Some(&off_by_user[..]));
        let _ = bootstick_core::system::hidden_command("reg.exe")
            .args(["delete", &format!(r"HKCU\{base}"), "/f"])
            .output();
    }
}
