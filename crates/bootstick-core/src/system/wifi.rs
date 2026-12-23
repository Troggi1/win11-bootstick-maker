//! Brings this PC's Wi-Fi network along to the new Windows (Native Wifi API, no localized
//! `netsh` output): reads the saved network on the creator PC and adds it on the new one.

use windows::core::{GUID, PCWSTR, PWSTR};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::WiFi::{
    dot11_BSS_type_infrastructure, wlan_connection_mode_profile, wlan_interface_state_connected,
    wlan_intf_opcode_current_connection, WlanCloseHandle, WlanConnect, WlanEnumInterfaces,
    WlanFreeMemory, WlanGetProfile, WlanGetProfileList, WlanOpenHandle, WlanQueryInterface,
    WlanSetProfile, WLAN_CONNECTION_ATTRIBUTES, WLAN_CONNECTION_PARAMETERS,
    WLAN_INTERFACE_INFO_LIST, WLAN_PROFILE_GET_PLAINTEXT_KEY, WLAN_PROFILE_INFO_LIST,
};

use crate::system::{to_wide_z, utf16_z_to_string};

/// File name of the saved network next to `bootstick-config.json` on the stick.
pub const WIFI_PROFILE_FILE: &str = "wifi.xml";

/// A saved Wi-Fi network of this PC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiNetwork {
    pub name: String,
    /// WLAN profile XML; contains the Wi-Fi password in plain text when read with `with_key`.
    pub xml: String,
}

struct Client(HANDLE);

impl Client {
    fn open() -> Option<Self> {
        let (mut version, mut h) = (0u32, HANDLE::default());
        // SAFETY: both out-pointers are valid stack locals; the handle is closed on drop.
        (unsafe { WlanOpenHandle(2, None, &mut version, &mut h) } == 0).then_some(Self(h))
    }

    /// All Wi-Fi adapters as `(id, is connected)`.
    fn adapters(&self) -> Vec<(GUID, bool)> {
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        // SAFETY: on success Windows allocates `list` with `dwNumberOfItems` entries behind the
        // one-element array; it is only read here and freed exactly once.
        unsafe {
            if WlanEnumInterfaces(self.0, None, &mut list) != 0 || list.is_null() {
                return Vec::new();
            }
            let items = std::slice::from_raw_parts(
                std::ptr::addr_of!((*list).InterfaceInfo).cast(),
                (*list).dwNumberOfItems as usize,
            )
            .iter()
            .map(
                |i: &windows::Win32::NetworkManagement::WiFi::WLAN_INTERFACE_INFO| {
                    (i.InterfaceGuid, i.isState == wlan_interface_state_connected)
                },
            )
            .collect();
            WlanFreeMemory(list.cast());
            items
        }
    }

    fn connected_profile(&self, adapter: &GUID) -> Option<String> {
        let (mut size, mut data) = (0u32, std::ptr::null_mut());
        // SAFETY: on success `data` points to a `WLAN_CONNECTION_ATTRIBUTES` of `size` bytes that
        // Windows allocated; the size is checked before reading and the memory freed once.
        unsafe {
            if WlanQueryInterface(
                self.0,
                adapter,
                wlan_intf_opcode_current_connection,
                None,
                &mut size,
                &mut data,
                None,
            ) != 0
                || data.is_null()
            {
                return None;
            }
            let name = (size as usize >= std::mem::size_of::<WLAN_CONNECTION_ATTRIBUTES>())
                .then(|| {
                    let name = std::ptr::addr_of!(
                        (*data.cast::<WLAN_CONNECTION_ATTRIBUTES>()).strProfileName
                    );
                    utf16_z_to_string(&name.read_unaligned())
                })
                .flatten();
            WlanFreeMemory(data);
            name
        }
    }

    /// Saved networks of the adapter, most preferred first.
    fn saved_profiles(&self, adapter: &GUID) -> Vec<String> {
        let mut list: *mut WLAN_PROFILE_INFO_LIST = std::ptr::null_mut();
        // SAFETY: same contract as in `adapters`.
        unsafe {
            if WlanGetProfileList(self.0, adapter, None, &mut list) != 0 || list.is_null() {
                return Vec::new();
            }
            let items = std::slice::from_raw_parts(
                std::ptr::addr_of!((*list).ProfileInfo).cast(),
                (*list).dwNumberOfItems as usize,
            )
            .iter()
            .filter_map(
                |p: &windows::Win32::NetworkManagement::WiFi::WLAN_PROFILE_INFO| {
                    utf16_z_to_string(&p.strProfileName)
                },
            )
            .collect();
            WlanFreeMemory(list.cast());
            items
        }
    }

    fn profile_xml(&self, adapter: &GUID, name: &str, with_key: bool) -> Option<String> {
        let (wide, mut xml) = (to_wide_z(name), PWSTR::null());
        let mut flags = if with_key {
            WLAN_PROFILE_GET_PLAINTEXT_KEY
        } else {
            0
        };
        // SAFETY: `wide` is NUL-terminated and outlives the call; `xml` is a NUL-terminated string
        // allocated by Windows on success, copied and freed once.
        unsafe {
            if WlanGetProfile(
                self.0,
                adapter,
                PCWSTR(wide.as_ptr()),
                None,
                &mut xml,
                Some(&mut flags),
                None,
            ) != 0
                || xml.is_null()
            {
                return None;
            }
            let text = xml.to_string().ok();
            WlanFreeMemory(xml.0.cast_const().cast());
            text
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        // SAFETY: the handle was opened by `open` and is closed exactly once.
        unsafe {
            WlanCloseHandle(self.0, None);
        }
    }
}

/// Networks with a user name or certificate (work, university) cannot be moved with a file.
fn is_home_network(xml: &str) -> bool {
    ["open", "OWE", "WPAPSK", "WPA2PSK", "WPA3SAE"]
        .iter()
        .any(|a| xml.contains(&format!("<authentication>{a}</authentication>")))
        && !xml.contains("<useOneX>true</useOneX>")
}

/// The Wi-Fi network this PC is connected to, otherwise its preferred saved one (e.g. a desktop
/// PC on a cable). Reading the password (`with_key`) needs admin rights.
pub fn current_network(with_key: bool) -> Option<WifiNetwork> {
    let client = Client::open()?;
    let mut adapters = client.adapters();
    adapters.sort_by_key(|(_, connected)| !connected);
    adapters.iter().find_map(|(id, connected)| {
        connected
            .then(|| client.connected_profile(id))
            .flatten()
            .into_iter()
            .chain(client.saved_profiles(id))
            .find_map(|name| {
                let xml = client.profile_xml(id, &name, with_key)?;
                let readable = !with_key || !xml.contains("<protected>true</protected>");
                (is_home_network(&xml) && readable).then(|| WifiNetwork {
                    name,
                    // The new PC must connect without a click.
                    xml: xml.replace(
                        "<connectionMode>manual</connectionMode>",
                        "<connectionMode>auto</connectionMode>",
                    ),
                })
            })
    })
}

/// Result of [`add_and_connect`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WifiResult {
    Added,
    /// No Wi-Fi adapter (yet), e.g. because its driver is still missing.
    NoAdapter,
    Failed(u32),
}

/// Saves the network for all users of this PC and connects to it.
pub fn add_and_connect(xml: &str) -> WifiResult {
    let Some(client) = Client::open() else {
        return WifiResult::NoAdapter;
    };
    let adapters = client.adapters();
    let Some((id, _)) = adapters.first() else {
        return WifiResult::NoAdapter;
    };
    let (wide, mut reason) = (to_wide_z(xml), 0u32);
    // SAFETY: `wide` is NUL-terminated and outlives the call; `reason` is a valid out-pointer.
    let code = unsafe {
        WlanSetProfile(
            client.0,
            id,
            0,
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            true,
            None,
            &mut reason,
        )
    };
    if code != 0 {
        return WifiResult::Failed(code);
    }
    if let Some(name) = profile_name(xml) {
        let name = to_wide_z(name);
        let params = WLAN_CONNECTION_PARAMETERS {
            wlanConnectionMode: wlan_connection_mode_profile,
            strProfile: PCWSTR(name.as_ptr()),
            pDot11Ssid: std::ptr::null_mut(),
            pDesiredBssidList: std::ptr::null_mut(),
            dot11BssType: dot11_BSS_type_infrastructure,
            dwFlags: 0,
        };
        // SAFETY: `params` and the profile name it points to outlive the call. A failure is fine:
        // the network is saved with automatic connection.
        unsafe {
            WlanConnect(client.0, id, &params, None);
        }
    }
    WifiResult::Added
}

/// Profile name from the XML (its first `<name>`), unescaped.
fn profile_name(xml: &str) -> Option<String> {
    let (_, rest) = xml.split_once("<name>")?;
    let (name, _) = rest.split_once("</name>")?;
    quick_xml::escape::unescape(name)
        .ok()
        .map(|n| n.into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_home_networks_are_brought_along() {
        for ok in ["open", "WPA2PSK", "WPA3SAE"] {
            assert!(is_home_network(&format!(
                "<authentication>{ok}</authentication><useOneX>false</useOneX>"
            )));
        }
        assert!(!is_home_network(
            "<authentication>WPA2</authentication><useOneX>true</useOneX>"
        ));
    }

    #[test]
    fn reads_escaped_profile_names() {
        assert_eq!(
            profile_name("<WLANProfile><name>Tom &amp; Ana</name><SSIDConfig><SSID><name>x</name>")
                .as_deref(),
            Some("Tom & Ana")
        );
        assert_eq!(profile_name("<WLANProfile/>"), None);
    }

    #[test]
    fn reading_this_pcs_network_never_panics() {
        if let Some(n) = current_network(false) {
            assert!(!n.name.is_empty() && is_home_network(&n.xml));
        }
    }
}
