//! Shared WMI COM initialization & connection helper (replaces repeated `COMLibrary::new` /
//! `assume_initialized` blocks across `hardware` and `usb`).

#[cfg(windows)]
use wmi::{COMLibrary, WMIConnection};

#[cfg(windows)]
pub fn connect_wmi() -> Option<WMIConnection> {
    let com = match COMLibrary::new() {
        Ok(c) => c,
        Err(_) => unsafe { COMLibrary::assume_initialized() },
    };
    WMIConnection::new(com).ok()
}

#[cfg(windows)]
pub fn connect_wmi_namespace(namespace: &str) -> Option<WMIConnection> {
    let com = match COMLibrary::new() {
        Ok(c) => c,
        Err(_) => unsafe { COMLibrary::assume_initialized() },
    };
    WMIConnection::with_namespace_path(namespace, com).ok()
}
