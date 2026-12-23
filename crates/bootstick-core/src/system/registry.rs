//! Shared Windows Registry read, write, and delete helpers (deduplicates Win32
//! `RegOpenKeyExW` / `RegQueryValueExW` / `RegSetValueExW` boilerplate across
//! `system`, `hardware`, `catalog`, and `usb`).

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::ERROR_MORE_DATA;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegEnumValueW, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE,
    REG_DWORD, REG_EXPAND_SZ, REG_MULTI_SZ, REG_OPTION_NON_VOLATILE, REG_SAM_FLAGS, REG_SZ,
    REG_VALUE_TYPE,
};

use crate::system::{to_wide_z, utf16_le_to_u16, utf16_z_to_string};

struct RegKey(HKEY);
impl RegKey {
    fn open(root: HKEY, subkey: &str, access: REG_SAM_FLAGS) -> Option<Self> {
        let (kw, mut h) = (to_wide_z(subkey), HKEY::default());
        // SAFETY: `kw` is a NUL-terminated UTF-16 buffer alive for the call, and `h` is a
        // stack-local out-pointer that `RegKey` owns and closes on drop when `is_ok()`.
        unsafe {
            RegOpenKeyExW(root, PCWSTR(kw.as_ptr()), 0, access, &mut h)
                .is_ok()
                .then_some(Self(h))
        }
    }
    fn create(root: HKEY, subkey: &str, access: REG_SAM_FLAGS) -> Result<Self, u32> {
        let (kw, mut h) = (to_wide_z(subkey), HKEY::default());
        // SAFETY: `kw` is a NUL-terminated UTF-16 buffer alive for the call, optional class and
        // security pointers are null/`None`, and `h` is a stack-local out-pointer owned by `RegKey`.
        let st = unsafe {
            RegCreateKeyExW(
                root,
                PCWSTR(kw.as_ptr()),
                0,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                access,
                None,
                &mut h,
                None,
            )
        };
        if st.is_ok() {
            Ok(Self(h))
        } else {
            Err(st.0)
        }
    }
}
impl Drop for RegKey {
    fn drop(&mut self) {
        // SAFETY: `self.0` is a valid registry handle opened or created by `RegKey` and is
        // closed exactly once on drop.
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn query_raw_hkey(h: HKEY, vw: &[u16]) -> Option<(REG_VALUE_TYPE, Vec<u8>)> {
    let (mut ty, mut len) = (REG_VALUE_TYPE::default(), 0u32);
    // SAFETY: `h` is an open registry key handle and `vw` is a NUL-terminated UTF-16 value name.
    // The first call queries the required byte length; the second writes at most `len` bytes into
    // `buf` (whose length equals `len`) and fails with `ERROR_MORE_DATA` if the value grew.
    unsafe {
        RegQueryValueExW(
            h,
            PCWSTR(vw.as_ptr()),
            None,
            Some(&mut ty),
            None,
            Some(&mut len),
        )
        .ok()
        .ok()?;
        let mut buf = vec![0u8; len as usize];
        RegQueryValueExW(
            h,
            PCWSTR(vw.as_ptr()),
            None,
            Some(&mut ty),
            Some(buf.as_mut_ptr()),
            Some(&mut len),
        )
        .ok()
        .ok()?;
        buf.truncate(len as usize);
        Some((ty, buf))
    }
}

/// Names of all values of a key (empty when the key does not exist).
pub fn list_value_names(root: HKEY, subkey: &str) -> Vec<String> {
    let Some(key) = RegKey::open(root, subkey, KEY_READ) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for i in 0.. {
        // 16,383 characters is the documented maximum length of a value name.
        let mut buf = vec![0u16; 16_384];
        let mut len = buf.len() as u32;
        // SAFETY: `key.0` is an open key and `buf`/`len` describe a writable buffer; the data and
        // type out-pointers are optional.
        let st = unsafe {
            RegEnumValueW(
                key.0,
                i,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
                None,
                None,
                None,
                None,
            )
        };
        if st.is_err() {
            break;
        }
        names.push(String::from_utf16_lossy(&buf[..len as usize]));
    }
    names
}

/// Reads a `REG_SZ` or `REG_EXPAND_SZ` string value from `HKEY_LOCAL_MACHINE`.
pub fn read_hklm_string(k: &str, v: &str) -> Option<String> {
    read_reg_string(HKEY_LOCAL_MACHINE, k, v)
}

/// Reads a `REG_SZ` or `REG_EXPAND_SZ` string value from `HKEY_CURRENT_USER`.
pub fn read_hkcu_string(k: &str, v: &str) -> Option<String> {
    read_reg_string(HKEY_CURRENT_USER, k, v)
}

/// Reads a `REG_DWORD` value from `HKEY_LOCAL_MACHINE`.
pub fn read_hklm_dword(k: &str, v: &str) -> Option<u32> {
    read_reg_dword(HKEY_LOCAL_MACHINE, k, v)
}

/// Reads a non-empty `REG_SZ` or `REG_EXPAND_SZ` string value from the given registry root.
pub fn read_reg_string(r: HKEY, k: &str, v: &str) -> Option<String> {
    query_string_value(RegKey::open(r, k, KEY_READ)?.0, &to_wide_z(v))
}

/// Reads a registry value's raw type tag and byte payload from the given registry root.
pub fn read_reg_raw(r: HKEY, k: &str, v: &str) -> Option<(REG_VALUE_TYPE, Vec<u8>)> {
    query_raw_hkey(RegKey::open(r, k, KEY_READ)?.0, &to_wide_z(v))
}

/// Reads a `REG_DWORD` value from the given registry root.
pub fn read_reg_dword(r: HKEY, k: &str, v: &str) -> Option<u32> {
    let (ty, raw) = read_reg_raw(r, k, v)?;
    (ty == REG_DWORD && raw.len() == 4)
        .then(|| u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
}

/// Creates or opens `r\k` and writes raw registry value bytes with the specified `REG_VALUE_TYPE`.
/// Returns `Err(win32_error_code)` if creating the key or writing the value fails.
pub fn write_reg_raw(
    r: HKEY,
    k: &str,
    v: &str,
    ty: REG_VALUE_TYPE,
    data: &[u8],
) -> Result<(), u32> {
    let key = RegKey::create(r, k, KEY_SET_VALUE)?;
    let vw = to_wide_z(v);
    // SAFETY: `key.0` is an open handle with `KEY_SET_VALUE`, `vw` is NUL-terminated UTF-16,
    // and `data` is a valid byte slice for the duration of the call.
    let st = unsafe { RegSetValueExW(key.0, PCWSTR(vw.as_ptr()), 0, ty, Some(data)) };
    if st.is_ok() {
        Ok(())
    } else {
        Err(st.0)
    }
}

/// Creates or opens `r\k` and writes a `REG_DWORD` value.
/// Returns `Err(win32_error_code)` on failure.
pub fn write_reg_dword(r: HKEY, k: &str, v: &str, val: u32) -> Result<(), u32> {
    write_reg_raw(r, k, v, REG_DWORD, &val.to_le_bytes())
}

/// Best-effort deletion of a registry value under `r\k` (no-op if the key or value does not exist).
pub fn delete_reg_value(r: HKEY, k: &str, v: &str) {
    if let Some(key) = RegKey::open(r, k, KEY_SET_VALUE) {
        let vw = to_wide_z(v);
        // SAFETY: `key.0` is an open handle with `KEY_SET_VALUE` and `vw` is NUL-terminated UTF-16.
        unsafe {
            let _ = RegDeleteValueW(key.0, PCWSTR(vw.as_ptr()));
        }
    }
}

/// Queries a `REG_SZ` or `REG_EXPAND_SZ` string value from an already-open `HKEY`.
/// `vw` must be a NUL-terminated UTF-16 value name (e.g. produced by [`crate::system::to_wide_z`]).
pub fn query_string_value(h: HKEY, vw: &[u16]) -> Option<String> {
    let (ty, raw) = query_raw_hkey(h, vw)?;
    ((ty == REG_SZ || ty == REG_EXPAND_SZ) && raw.len() >= 2)
        .then(|| utf16_z_to_string(&utf16_le_to_u16(&raw)))
        .flatten()
}

/// Reads a `REG_MULTI_SZ` value from `HKEY_CURRENT_USER` as a list of non-empty strings.
pub fn read_hkcu_multi_sz(k: &str, v: &str) -> Option<Vec<String>> {
    let (ty, raw) = read_reg_raw(HKEY_CURRENT_USER, k, v)?;
    (ty == REG_MULTI_SZ && raw.len() >= 2).then(|| {
        utf16_le_to_u16(&raw)
            .split(|&c| c == 0)
            .map(|p| String::from_utf16_lossy(p).trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    })
}

/// Lists all `REG_DWORD` values `(name, data)` directly under an `HKEY_CURRENT_USER` subkey.
pub fn list_hkcu_dword_values(subkey: &str) -> Vec<(String, u32)> {
    let Some(key) = RegKey::open(HKEY_CURRENT_USER, subkey, KEY_READ) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for i in 0..256u32 {
        let (mut name, mut nlen, mut ty, mut data, mut dlen) =
            ([0u16; 256], 256u32, 0u32, 0u32, 4u32);
        // SAFETY: `key.0` is open with `KEY_READ`; `name` has capacity `nlen` (256 `u16`s) and
        // `data` has capacity `dlen` (4 bytes). `RegEnumValueW` respects both buffer bounds and
        // returns `ERROR_MORE_DATA` if a value exceeds them.
        let st = unsafe {
            RegEnumValueW(
                key.0,
                i,
                PWSTR(name.as_mut_ptr()),
                &mut nlen,
                None,
                Some(&mut ty),
                Some(&mut data as *mut u32 as *mut u8),
                Some(&mut dlen),
            )
        };
        if st.is_err() {
            // ERROR_MORE_DATA (non-DWORD value larger than 4 bytes) -> skip; anything else -> end.
            if st == ERROR_MORE_DATA {
                continue;
            }
            break;
        }
        if REG_VALUE_TYPE(ty) == REG_DWORD && dlen == 4 {
            out.push((String::from_utf16_lossy(&name[..nlen as usize]), data));
        }
    }
    out
}
