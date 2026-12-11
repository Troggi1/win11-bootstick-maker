//! Shared Windows Registry read helpers (deduplicates Win32 `RegOpenKeyExW` / `RegQueryValueExW`
//! boilerplate across `system`, `hardware`, `catalog`, and `usb`).

#[cfg(windows)]
use windows::core::PCWSTR;
#[cfg(windows)]
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumValueW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER,
    HKEY_LOCAL_MACHINE, KEY_READ, REG_DWORD, REG_EXPAND_SZ, REG_MULTI_SZ, REG_SZ, REG_VALUE_TYPE,
};

#[cfg(windows)]
pub fn read_hklm_string(subkey: &str, value_name: &str) -> Option<String> {
    read_reg_string(HKEY_LOCAL_MACHINE, subkey, value_name)
}

#[cfg(windows)]
pub fn read_hkcu_string(subkey: &str, value_name: &str) -> Option<String> {
    read_reg_string(HKEY_CURRENT_USER, subkey, value_name)
}

#[cfg(windows)]
pub fn read_hklm_dword(subkey: &str, value_name: &str) -> Option<u32> {
    read_reg_dword(HKEY_LOCAL_MACHINE, subkey, value_name)
}

#[cfg(windows)]
pub fn read_reg_string(root: HKEY, subkey: &str, value_name: &str) -> Option<String> {
    let mut key_w: Vec<u16> = subkey.encode_utf16().collect();
    key_w.push(0);
    let mut val_w: Vec<u16> = value_name.encode_utf16().collect();
    val_w.push(0);

    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(root, PCWSTR(key_w.as_ptr()), 0, KEY_READ, &mut hkey).is_err() {
            return None;
        }
        let result = query_string_value(hkey, &val_w);
        let _ = RegCloseKey(hkey);
        result
    }
}

#[cfg(windows)]
pub fn read_reg_dword(root: HKEY, subkey: &str, value_name: &str) -> Option<u32> {
    let mut key_w: Vec<u16> = subkey.encode_utf16().collect();
    key_w.push(0);
    let mut val_w: Vec<u16> = value_name.encode_utf16().collect();
    val_w.push(0);

    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(root, PCWSTR(key_w.as_ptr()), 0, KEY_READ, &mut hkey).is_err() {
            return None;
        }
        let mut reg_type = REG_VALUE_TYPE::default();
        let mut data = 0u32;
        let mut byte_len = std::mem::size_of::<u32>() as u32;
        let ok = RegQueryValueExW(
            hkey,
            PCWSTR(val_w.as_ptr()),
            None,
            Some(&mut reg_type),
            Some(&mut data as *mut u32 as *mut u8),
            Some(&mut byte_len),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        if ok && reg_type == REG_DWORD {
            Some(data)
        } else {
            None
        }
    }
}

#[cfg(windows)]
pub fn query_string_value(hkey: HKEY, val_w: &[u16]) -> Option<String> {
    unsafe {
        let mut reg_type = REG_VALUE_TYPE::default();
        let mut byte_len = 0u32;
        if RegQueryValueExW(
            hkey,
            PCWSTR(val_w.as_ptr()),
            None,
            Some(&mut reg_type),
            None,
            Some(&mut byte_len),
        )
        .is_err()
        {
            return None;
        }
        if (reg_type != REG_SZ && reg_type != REG_EXPAND_SZ) || byte_len < 2 {
            return None;
        }
        let mut raw = vec![0u8; byte_len as usize];
        if RegQueryValueExW(
            hkey,
            PCWSTR(val_w.as_ptr()),
            None,
            Some(&mut reg_type),
            Some(raw.as_mut_ptr()),
            Some(&mut byte_len),
        )
        .is_err()
        {
            return None;
        }
        let units: Vec<u16> = raw[..byte_len as usize]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        let len = units.iter().position(|&c| c == 0).unwrap_or(units.len());
        let s = String::from_utf16_lossy(&units[..len]).trim().to_string();
        (!s.is_empty()).then_some(s)
    }
}

/// Reads a `REG_MULTI_SZ` value from `HKEY_CURRENT_USER` as a list of non-empty strings.
#[cfg(windows)]
pub fn read_hkcu_multi_sz(subkey: &str, value_name: &str) -> Option<Vec<String>> {
    let mut key_w: Vec<u16> = subkey.encode_utf16().collect();
    key_w.push(0);
    let mut val_w: Vec<u16> = value_name.encode_utf16().collect();
    val_w.push(0);

    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(key_w.as_ptr()), 0, KEY_READ, &mut hkey)
            .is_err()
        {
            return None;
        }
        let mut reg_type = REG_VALUE_TYPE::default();
        let mut byte_len = 0u32;
        let mut result = None;
        if RegQueryValueExW(
            hkey,
            PCWSTR(val_w.as_ptr()),
            None,
            Some(&mut reg_type),
            None,
            Some(&mut byte_len),
        )
        .is_ok()
            && reg_type == REG_MULTI_SZ
            && byte_len >= 2
        {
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
                result = Some(
                    units
                        .split(|&c| c == 0)
                        .map(|part| String::from_utf16_lossy(part).trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect(),
                );
            }
        }
        let _ = RegCloseKey(hkey);
        result
    }
}

/// Lists all `REG_DWORD` values (name, data) directly under an `HKEY_CURRENT_USER` subkey.
#[cfg(windows)]
pub fn list_hkcu_dword_values(subkey: &str) -> Vec<(String, u32)> {
    let mut key_w: Vec<u16> = subkey.encode_utf16().collect();
    key_w.push(0);
    let mut out = Vec::new();

    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(key_w.as_ptr()), 0, KEY_READ, &mut hkey)
            .is_err()
        {
            return out;
        }
        for index in 0..256u32 {
            let mut name = [0u16; 256];
            let mut name_len = name.len() as u32;
            let mut reg_type = 0u32;
            let mut data = 0u32;
            let mut data_len = std::mem::size_of::<u32>() as u32;
            let status = RegEnumValueW(
                hkey,
                index,
                windows::core::PWSTR(name.as_mut_ptr()),
                &mut name_len,
                None,
                Some(&mut reg_type),
                Some(&mut data as *mut u32 as *mut u8),
                Some(&mut data_len),
            );
            if status.is_err() {
                // ERROR_MORE_DATA (non-DWORD value larger than 4 bytes) → skip; anything else → end
                if status == windows::Win32::Foundation::ERROR_MORE_DATA {
                    continue;
                }
                break;
            }
            if REG_VALUE_TYPE(reg_type) == REG_DWORD {
                out.push((String::from_utf16_lossy(&name[..name_len as usize]), data));
            }
        }
        let _ = RegCloseKey(hkey);
    }
    out
}
