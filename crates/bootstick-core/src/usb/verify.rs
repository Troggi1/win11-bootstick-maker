//! Post-copy verification of files written to the USB drive.
//!
//! Uses **unbuffered reads** (`FILE_FLAG_NO_BUFFERING` with 4 KiB-aligned buffers) on Windows so
//! verification reads directly from the USB flash storage instead of returning warm RAM cache data.

use std::alloc::{alloc, dealloc, Layout};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use sha2::{Digest, Sha256};

use crate::error::{BootstickError, Result};

/// A 4096-byte-aligned read buffer satisfying both 512-byte and 4096-byte sector alignments
/// required by Win32 `FILE_FLAG_NO_BUFFERING`.
struct AlignedBuf {
    ptr: *mut u8,
    layout: Layout,
}

impl AlignedBuf {
    fn new(size: usize, align: usize) -> Self {
        let layout = Layout::from_size_align(size, align).expect("valid aligned buffer layout");
        let ptr = unsafe { alloc(layout) };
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

/// Computes the SHA-256 hex digest of `path` using **unbuffered** I/O (`FILE_FLAG_NO_BUFFERING`)
/// on Windows so the Windows file cache cannot mask flash write corruption.
pub fn sha256_file_unbuffered(path: &Path, cancel: &AtomicBool) -> Result<String> {
    sha256_file_unbuffered_with_progress(path, cancel, |_| {})
}

/// Same as [`sha256_file_unbuffered`], invoking `on_chunk(bytes_read)` after each read chunk so
/// callers can report live verification throughput (`MB/s`) and ETA.
pub fn sha256_file_unbuffered_with_progress<F>(
    path: &Path,
    cancel: &AtomicBool,
    mut on_chunk: F,
) -> Result<String>
where
    F: FnMut(u64),
{
    #[cfg(windows)]
    {
        if let Some(hex) = sha256_file_win32_no_buffering(path, cancel, &mut on_chunk)? {
            return Ok(hex);
        }
    }
    sha256_file_buffered(path, cancel, &mut on_chunk)
}

/// Computes the SHA-256 hex digest of an in-memory byte slice.
pub fn sha256_bytes(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha256_file_buffered<F>(path: &Path, cancel: &AtomicBool, on_chunk: &mut F) -> Result<String>
where
    F: FnMut(u64),
{
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(BootstickError::UsbOperationFailed(
                "Verification cancelled by user.".into(),
            ));
        }
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        on_chunk(n as u64);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

#[cfg(windows)]
fn sha256_file_win32_no_buffering<F>(
    path: &Path,
    cancel: &AtomicBool,
    on_chunk: &mut F,
) -> Result<Option<String>>
where
    F: FnMut(u64),
{
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, INVALID_HANDLE_VALUE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, ReadFile, FILE_FLAG_NO_BUFFERING, FILE_FLAG_SEQUENTIAL_SCAN, FILE_SHARE_READ,
        OPEN_EXISTING,
    };

    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    wide.push(0);

    let handle = unsafe {
        match CreateFileW(
            PCWSTR(wide.as_ptr()),
            GENERIC_READ.0,
            FILE_SHARE_READ,
            None,
            OPEN_EXISTING,
            FILE_FLAG_NO_BUFFERING | FILE_FLAG_SEQUENTIAL_SCAN,
            None,
        ) {
            Ok(h) if h != INVALID_HANDLE_VALUE => h,
            // Some virtual/network filesystems reject FILE_FLAG_NO_BUFFERING -> fallback
            _ => return Ok(None),
        }
    };

    // 256 KiB buffer, 4 KiB aligned (multiple of both 512 and 4096 physical sector sizes)
    let mut aligned = AlignedBuf::new(256 * 1024, 4096);
    let mut hasher = Sha256::new();
    let mut read_err: Option<BootstickError> = None;

    loop {
        if cancel.load(Ordering::Relaxed) {
            read_err = Some(BootstickError::UsbOperationFailed(
                "Verification cancelled by user.".into(),
            ));
            break;
        }
        let mut bytes_read = 0u32;
        let ok = unsafe {
            ReadFile(
                handle,
                Some(aligned.as_mut_slice()),
                Some(&mut bytes_read),
                None,
            )
            .is_ok()
        };
        if !ok {
            read_err = Some(BootstickError::Io(std::io::Error::last_os_error()));
            break;
        }
        if bytes_read == 0 {
            break;
        }
        hasher.update(&aligned.as_mut_slice()[..bytes_read as usize]);
        on_chunk(bytes_read as u64);
    }

    unsafe {
        let _ = CloseHandle(handle);
    }

    if let Some(err) = read_err {
        return Err(err);
    }

    Ok(Some(
        hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect(),
    ))
}

/// Target file to verify after writing to the USB stick.
#[derive(Debug, Clone)]
pub enum VerifyEntry {
    /// Verify `dest` matches `expected_size` and `expected_sha256` (e.g. generated XML/JSON).
    ExpectedHash {
        label: String,
        dest: PathBuf,
        expected_size: u64,
        expected_sha256: String,
    },
    /// Verify `dest` matches `source` in both exact size and unbuffered SHA-256.
    SourceCopy {
        label: String,
        source: PathBuf,
        dest: PathBuf,
    },
}

/// Progress snapshot emitted during [`verify_entries`].
#[derive(Debug, Clone)]
pub struct VerifyProgress<'a> {
    pub item_index: usize,
    pub item_total: usize,
    pub label: &'a str,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub is_item_start: bool,
}

/// Verifies every entry by reading `dest` **unbuffered** (bypassing Windows file cache),
/// reporting cumulative verified bytes for live throughput (`MB/s`) and ETA display.
pub fn verify_entries<F>(
    entries: &[VerifyEntry],
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<usize>
where
    F: FnMut(VerifyProgress<'_>),
{
    let total = entries.len();
    let total_bytes: u64 = entries
        .iter()
        .map(|e| match e {
            VerifyEntry::ExpectedHash { expected_size, .. } => *expected_size,
            VerifyEntry::SourceCopy { source, .. } => {
                std::fs::metadata(source).map(|m| m.len()).unwrap_or(0)
            }
        })
        .sum();
    let mut done_bytes = 0u64;
    let mut last_report_bytes = 0u64;

    for (idx, entry) in entries.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(BootstickError::UsbOperationFailed(
                "Verification cancelled by user.".into(),
            ));
        }
        match entry {
            VerifyEntry::ExpectedHash {
                label,
                dest,
                expected_size,
                expected_sha256,
            } => {
                on_progress(VerifyProgress {
                    item_index: idx,
                    item_total: total,
                    label,
                    bytes_done: done_bytes,
                    bytes_total: total_bytes,
                    is_item_start: true,
                });
                let actual_size = std::fs::metadata(dest)
                    .map_err(|e| {
                        BootstickError::UsbOperationFailed(format!(
                            "Verification failed: '{label}' missing on target ({e})."
                        ))
                    })?
                    .len();
                if actual_size != *expected_size {
                    return Err(BootstickError::UsbOperationFailed(format!(
                        "Verification failed: '{label}' size mismatch (expected {expected_size} B, got {actual_size} B). The USB drive may be faulty or counterfeit."
                    )));
                }
                let actual_hash = sha256_file_unbuffered_with_progress(dest, cancel, |n| {
                    done_bytes = done_bytes.saturating_add(n);
                    if done_bytes.saturating_sub(last_report_bytes) >= 4 * 1024 * 1024 {
                        last_report_bytes = done_bytes;
                        on_progress(VerifyProgress {
                            item_index: idx,
                            item_total: total,
                            label,
                            bytes_done: done_bytes,
                            bytes_total: total_bytes,
                            is_item_start: false,
                        });
                    }
                })?;
                if !actual_hash.eq_ignore_ascii_case(expected_sha256) {
                    return Err(BootstickError::UsbOperationFailed(format!(
                        "Verification failed: '{label}' SHA-256 mismatch when reading back from the USB drive. The USB drive may be faulty or counterfeit."
                    )));
                }
            }
            VerifyEntry::SourceCopy {
                label,
                source,
                dest,
            } => {
                on_progress(VerifyProgress {
                    item_index: idx,
                    item_total: total,
                    label,
                    bytes_done: done_bytes,
                    bytes_total: total_bytes,
                    is_item_start: true,
                });
                let src_size = std::fs::metadata(source)?.len();
                let dst_size = std::fs::metadata(dest)
                    .map_err(|e| {
                        BootstickError::UsbOperationFailed(format!(
                            "Verification failed: '{label}' missing on target ({e})."
                        ))
                    })?
                    .len();
                if src_size != dst_size {
                    return Err(BootstickError::UsbOperationFailed(format!(
                        "Verification failed: '{label}' size mismatch (source {src_size} B, USB {dst_size} B). The USB drive may be faulty or counterfeit."
                    )));
                }
                let mut noop = |_: u64| {};
                let src_hash = sha256_file_buffered(source, cancel, &mut noop)?;
                let dst_hash = sha256_file_unbuffered_with_progress(dest, cancel, |n| {
                    done_bytes = done_bytes.saturating_add(n);
                    if done_bytes.saturating_sub(last_report_bytes) >= 4 * 1024 * 1024 {
                        last_report_bytes = done_bytes;
                        on_progress(VerifyProgress {
                            item_index: idx,
                            item_total: total,
                            label,
                            bytes_done: done_bytes,
                            bytes_total: total_bytes,
                            is_item_start: false,
                        });
                    }
                })?;
                if !src_hash.eq_ignore_ascii_case(&dst_hash) {
                    return Err(BootstickError::UsbOperationFailed(format!(
                        "Verification failed: '{label}' content mismatch when reading back from USB. The USB drive may be faulty or counterfeit."
                    )));
                }
            }
        }
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unbuffered_sha256_matches_non_sector_aligned_file_and_detects_corruption() {
        let dir = std::env::temp_dir().join(format!("bootstick_verify_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // Intentionally NOT a multiple of 512 or 4096 bytes!
        let payload: Vec<u8> = (0..100_123u32).map(|i| (i % 251) as u8).collect();
        let file = dir.join("payload.bin");
        std::fs::write(&file, &payload).unwrap();

        let expected = sha256_bytes(&payload);
        let cancel = AtomicBool::new(false);
        let actual = sha256_file_unbuffered(&file, &cancel).expect("unbuffered hash must succeed");
        assert_eq!(actual, expected);

        let ok = verify_entries(
            &[VerifyEntry::ExpectedHash {
                label: "payload.bin".into(),
                dest: file.clone(),
                expected_size: payload.len() as u64,
                expected_sha256: expected.clone(),
            }],
            &cancel,
            |_| {},
        );
        assert_eq!(ok.unwrap(), 1);

        // Corrupt a single byte and confirm verify_entries catches it
        let mut corrupted = payload.clone();
        corrupted[50_000] ^= 0xFF;
        std::fs::write(&file, &corrupted).unwrap();
        let failed = verify_entries(
            &[VerifyEntry::ExpectedHash {
                label: "payload.bin".into(),
                dest: file.clone(),
                expected_size: payload.len() as u64,
                expected_sha256: expected,
            }],
            &cancel,
            |_| {},
        );
        assert!(failed.is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
