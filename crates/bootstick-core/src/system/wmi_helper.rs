//! Shared WMI COM initialization and connection helper (replaces repeated
//! `COMLibrary::new` / `assume_initialized` blocks across `hardware` and `usb`).

use wmi::{COMLibrary, WMIConnection};

/// Connects to the default `ROOT\CIMV2` WMI namespace on the current thread.
pub fn connect_wmi() -> Option<WMIConnection> {
    connect_wmi_namespace(r"ROOT\CIMV2")
}

/// Connects to the specified WMI `namespace` on the current thread, reusing an
/// existing COM apartment if COM was already initialized on this thread.
pub fn connect_wmi_namespace(namespace: &str) -> Option<WMIConnection> {
    let com = COMLibrary::new().unwrap_or_else(|_| {
        // SAFETY: `COMLibrary::new()` failed, which occurs when COM is already initialized on
        // this thread (e.g. under a different apartment model by a GUI/shell framework).
        // `assume_initialized` borrows the existing COM state without calling `CoUninitialize`.
        unsafe { COMLibrary::assume_initialized() }
    });
    WMIConnection::with_namespace_path(namespace, com).ok()
}
