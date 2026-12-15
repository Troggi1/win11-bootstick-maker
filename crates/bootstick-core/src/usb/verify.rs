use std::alloc::{alloc_zeroed, dealloc, Layout};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use sha2::{Digest, Sha256};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED, GENERIC_READ,
    INVALID_HANDLE_VALUE,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, FILE_FLAG_NO_BUFFERING, FILE_FLAG_SEQUENTIAL_SCAN, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};

use crate::error::{BootstickError, Result};
use crate::system::{to_wide_z, OwnedHandle};
use crate::usb::check_cancelled;

struct AlignedBuf {
    ptr: *mut u8,
    layout: Layout,
}
impl AlignedBuf {
    fn new(size: usize, align: usize) -> Self {
        assert!(size > 0);
        let layout = Layout::from_size_align(size, align).expect("valid aligned buffer layout");
        let ptr = unsafe { alloc_zeroed(layout) };
        if ptr.is_null() {
            std::alloc::handle_alloc_error(layout);
        }
        Self { ptr, layout }
    }
    fn as_mut_slice(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.layout.size()) }
    }
}
impl Drop for AlignedBuf {
    fn drop(&mut self) {
        unsafe { dealloc(self.ptr, self.layout) };
    }
}

pub fn sha256_bytes(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub fn sha256_file_stream(path: &Path) -> std::io::Result<String> {
    match sha256_file_buffered(path, None, &mut |_| {}) {
        Ok(hex) => Ok(hex),
        Err(BootstickError::Io(e)) => Err(e),
        Err(e) => Err(std::io::Error::other(e.to_string())),
    }
}

fn sha256_file_buffered<F: FnMut(u64)>(
    path: &Path,
    cancel: Option<&AtomicBool>,
    on_chunk: &mut F,
) -> Result<String> {
    let (mut f, mut h, mut buf) = (
        std::fs::File::open(path)?,
        Sha256::new(),
        vec![0u8; 256 * 1024],
    );
    loop {
        if let Some(c) = cancel {
            check_cancelled(c, "Verification cancelled by user.")?;
        }
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        on_chunk(n as u64);
    }
    Ok(format!("{:x}", h.finalize()))
}

pub fn sha256_file_unbuffered_with_progress<F: FnMut(u64)>(
    path: &Path,
    cancel: &AtomicBool,
    mut on_chunk: F,
) -> Result<String> {
    let w = to_wide_z(path);
    let handle = match unsafe {
        CreateFileW(
            PCWSTR(w.as_ptr()),
            GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_NO_BUFFERING | FILE_FLAG_SEQUENTIAL_SCAN,
            None,
        )
    } {
        Ok(h) if h != INVALID_HANDLE_VALUE => Some(OwnedHandle(h)),
        Err(e)
            if [
                ERROR_INVALID_PARAMETER,
                ERROR_NOT_SUPPORTED,
                ERROR_INVALID_FUNCTION,
            ]
            .iter()
            .any(|c| c.to_hresult() == e.code()) =>
        {
            None
        }
        Err(e) => {
            return Err(BootstickError::Io(std::io::Error::from_raw_os_error(
                e.code().0,
            )))
        }
        Ok(_) => None,
    };
    let Some(h) = handle else {
        return sha256_file_buffered(path, Some(cancel), &mut on_chunk);
    };
    let (mut buf, mut hasher) = (AlignedBuf::new(256 * 1024, 4096), Sha256::new());
    loop {
        check_cancelled(cancel, "Verification cancelled by user.")?;
        let mut n = 0u32;
        if unsafe { ReadFile(h.0, Some(buf.as_mut_slice()), Some(&mut n), None) }.is_err() {
            return Err(BootstickError::Io(std::io::Error::last_os_error()));
        }
        if n == 0 {
            break;
        }
        hasher.update(&buf.as_mut_slice()[..n as usize]);
        on_chunk(n as u64);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

#[derive(Debug, Clone)]
pub struct VerifyEntry {
    pub label: String,
    pub dest: PathBuf,
    pub expected: Option<(u64, String)>,
}

impl VerifyEntry {
    pub fn hashed(label: impl Into<String>, dest: PathBuf, sz: u64, sha: String) -> Self {
        Self {
            label: label.into(),
            dest,
            expected: Some((sz, sha)),
        }
    }
    pub fn readable(label: impl Into<String>, dest: PathBuf) -> Self {
        Self {
            label: label.into(),
            dest,
            expected: None,
        }
    }
    fn byte_len(&self) -> u64 {
        self.expected
            .as_ref()
            .map(|(s, _)| *s)
            .unwrap_or_else(|| std::fs::metadata(&self.dest).map(|m| m.len()).unwrap_or(0))
    }
}

#[derive(Debug, Clone)]
pub struct VerifyProgress<'a> {
    pub item_index: usize,
    pub item_total: usize,
    pub label: &'a str,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub is_item_start: bool,
}

pub fn verify_entries<F: FnMut(VerifyProgress<'_>)>(
    entries: &[VerifyEntry],
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<usize> {
    let err = |m: String| BootstickError::UsbOperationFailed(m);
    let (total, total_bytes, mut done, mut last) = (
        entries.len(),
        entries.iter().map(VerifyEntry::byte_len).sum(),
        0u64,
        0u64,
    );
    for (idx, e) in entries.iter().enumerate() {
        check_cancelled(cancel, "Verification cancelled by user.")?;
        let lbl = e.label.as_str();
        let sz = std::fs::metadata(&e.dest)
            .map_err(|x| {
                err(format!(
                    "Verification failed: '{lbl}' missing on target ({x})."
                ))
            })?
            .len();
        match &e.expected {
            Some((exp, _)) if sz != *exp => return Err(err(format!("Verification failed: '{lbl}' size mismatch (expected {exp} B, got {sz} B). The USB drive may be faulty or counterfeit."))),
            None if sz == 0 => return Err(err(format!("Verification failed: '{lbl}' is empty on target."))),
            _ => {}
        }
        let mk = |d, start| VerifyProgress {
            item_index: idx,
            item_total: total,
            label: lbl,
            bytes_done: d,
            bytes_total: total_bytes,
            is_item_start: start,
        };
        on_progress(mk(done, true));
        let actual = sha256_file_unbuffered_with_progress(&e.dest, cancel, |n| {
            done = done.saturating_add(n);
            if done.saturating_sub(last) >= 4 * 1024 * 1024 {
                last = done;
                on_progress(mk(done, false));
            }
        })?;
        if let Some((_, exp)) = &e.expected {
            if !actual.eq_ignore_ascii_case(exp) {
                return Err(err(format!("Verification failed: '{lbl}' SHA-256 mismatch when reading back from the USB drive. The USB drive may be faulty or counterfeit.")));
            }
        }
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usb::TestDir;

    #[test]
    fn unbuffered_sha256_matches_non_sector_aligned_file_and_detects_corruption() {
        let dir = TestDir::new("verify");
        let mut payload: Vec<u8> = (0..100_123u32).map(|i| (i % 251) as u8).collect();
        let file = dir.0.join("payload.bin");
        std::fs::write(&file, &payload).unwrap();
        let (exp, cancel) = (sha256_bytes(&payload), AtomicBool::new(false));
        assert_eq!(
            (
                sha256_file_unbuffered_with_progress(&file, &cancel, |_| {}).unwrap(),
                sha256_file_stream(&file).unwrap()
            ),
            (exp.clone(), exp.clone())
        );
        let entry = VerifyEntry::hashed("payload.bin", file.clone(), payload.len() as u64, exp);
        assert_eq!(
            verify_entries(std::slice::from_ref(&entry), &cancel, |_| {}).unwrap(),
            1
        );
        payload[50_000] ^= 0xFF;
        std::fs::write(&file, &payload).unwrap();
        assert!(verify_entries(&[entry], &cancel, |_| {}).is_err());
    }
}
