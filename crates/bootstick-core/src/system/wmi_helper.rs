use wmi::{COMLibrary, WMIConnection};

pub fn connect_wmi() -> Option<WMIConnection> {
    connect_wmi_namespace(r"ROOT\CIMV2")
}

pub fn connect_wmi_namespace(namespace: &str) -> Option<WMIConnection> {
    let com = COMLibrary::new().unwrap_or_else(|_| unsafe { COMLibrary::assume_initialized() });
    WMIConnection::with_namespace_path(namespace, com).ok()
}
