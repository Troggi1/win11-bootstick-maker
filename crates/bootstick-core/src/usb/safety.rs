//! Hard pre-format safety checks that block destructive operations against system,
//! boot, non-USB, or undersized disks.

use std::path::Path;

use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{
    CreateFileW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW, FILE_FLAGS_AND_ATTRIBUTES,
    FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Ioctl::{IOCTL_STORAGE_GET_DEVICE_NUMBER, STORAGE_DEVICE_NUMBER};
use windows::Win32::System::IO::DeviceIoControl;

use crate::error::{BootstickError, Result};
use crate::system::{to_wide_z, utf16_z_to_string, OwnedHandle};
use crate::usb::discovery::UsbDriveInfo;
use crate::usb::{to_gib, GIB};

/// Minimum required USB stick capacity (~7 GiB to accept nominal 8 GB sticks).
pub const MIN_USB_SIZE_BYTES: u64 = 7 * GIB;

/// `FILE_DEVICE_DISK` from the Windows SDK (`winioctl.h`), not exported by the `windows` crate.
const FILE_DEVICE_DISK: u32 = 7;

fn norm_letter(raw: &str) -> String {
    raw.trim()
        .trim_end_matches(['\\', ':'])
        .to_ascii_uppercase()
}

/// Enforces hard safety rules before any destructive disk formatting is allowed.
pub fn validate_usb_target(drive: &UsbDriveInfo, min_bytes: u64) -> Result<()> {
    let err = |m: String| Err(BootstickError::UsbSafetyViolation(m));
    if drive.is_system_or_boot {
        return err(format!(
            "Disk {} ({}) is a system or boot drive and cannot be formatted.",
            drive.disk_number, drive.friendly_name
        ));
    }
    let sys = norm_letter(&std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()));
    for l in &drive.drive_letters {
        let norm = norm_letter(l);
        if norm == sys || norm == "C" {
            return err(format!(
                "Disk {} contains the system drive ({norm}:) and is protected.",
                drive.disk_number
            ));
        }
    }
    if !drive.bus_type.eq_ignore_ascii_case("USB") {
        return err(format!(
            "Disk {} is not a USB device (BusType: '{}'). Only USB flash drives are allowed.",
            drive.disk_number, drive.bus_type
        ));
    }
    if drive.size_bytes < min_bytes {
        return err(format!("The selected USB drive is only {:.1} GB (at least {:.1} GB required, 16 GB+ recommended).", drive.size_gb(), to_gib(min_bytes)));
    }
    Ok(())
}

/// Returns the storage device (type and number) that holds `path`, or `None` for network paths
/// and volumes without a single physical device. Follows drive letters, mounted folders, `subst`
/// drives, and links. Needs no administrator rights.
fn storage_device_of(path: &Path) -> Option<STORAGE_DEVICE_NUMBER> {
    let real = to_wide_z(std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()));
    let (mut mount, mut volume) = (vec![0u16; 32_768], [0u16; 64]);
    // SAFETY: `real` is NUL-terminated and `mount` is a writable, zero-initialized buffer whose
    // length is passed with the slice; it therefore stays NUL-terminated for the second call,
    // which writes a volume GUID path (at most 50 characters) into `volume`.
    unsafe {
        GetVolumePathNameW(PCWSTR(real.as_ptr()), &mut mount).ok()?;
        GetVolumeNameForVolumeMountPointW(PCWSTR(mount.as_ptr()), &mut volume).ok()?;
    }
    // Without the trailing backslash the path names the volume device instead of its root folder.
    let device = to_wide_z(utf16_z_to_string(&volume)?.trim_end_matches('\\'));
    let (mut num, mut ret) = (STORAGE_DEVICE_NUMBER::default(), 0u32);
    // SAFETY: `device` is NUL-terminated and alive across the call. Access 0 only allows querying
    // attributes. The handle is owned by `OwnedHandle`, and `num`/`ret` are stack-local
    // out-pointers with the exact size of `STORAGE_DEVICE_NUMBER`.
    unsafe {
        let handle = OwnedHandle(
            CreateFileW(
                PCWSTR(device.as_ptr()),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
            .ok()?,
        );
        DeviceIoControl(
            handle.0,
            IOCTL_STORAGE_GET_DEVICE_NUMBER,
            None,
            0,
            Some(&mut num as *mut _ as *mut _),
            std::mem::size_of::<STORAGE_DEVICE_NUMBER>() as u32,
            Some(&mut ret),
            None,
        )
        .ok()?;
    }
    Some(num)
}

fn is_on_drive(drive: &UsbDriveInfo, path: &Path) -> bool {
    match storage_device_of(path) {
        // Optical drives (e.g. a mounted ISO) have their own numbering, so compare the type too.
        Some(d) => d.DeviceType == FILE_DEVICE_DISK && d.DeviceNumber == drive.disk_number,
        None => {
            let raw = path.to_string_lossy();
            let letter = norm_letter(raw.split(['\\', '/']).next().unwrap_or_default());
            !letter.is_empty() && drive.drive_letters.iter().any(|l| norm_letter(l) == letter)
        }
    }
}

/// Blocks a build when a source file is stored on the USB drive that is about to be erased: it
/// would be gone before it could be copied.
pub fn ensure_not_on_target(drive: &UsbDriveInfo, path: &Path, what: &str) -> Result<()> {
    if is_on_drive(drive, path) {
        return Err(BootstickError::UsbSafetyViolation(format!(
            "{what} is stored on the USB drive that will be erased ({}). Copy it to another drive and select it there. The USB drive was NOT formatted.",
            path.display()
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usb::TestDir;

    fn sample_usb() -> UsbDriveInfo {
        UsbDriveInfo {
            disk_number: 2,
            friendly_name: "SanDisk Ultra USB 3.0".into(),
            serial_number: "123456".into(),
            unique_id: r"USBSTOR\DISK&VEN_SANDISK\123456".into(),
            size_bytes: 32 * GIB,
            drive_letters: vec!["E:".into()],
            bus_type: "USB".into(),
            is_system_or_boot: false,
            is_removable: true,
            media_type: "Removable Media".into(),
            firmware_version: String::new(),
        }
    }

    #[test]
    fn accepts_valid_usb_stick() {
        assert!(validate_usb_target(&sample_usb(), MIN_USB_SIZE_BYTES).is_ok());
    }

    #[test]
    fn blocks_system_disk() {
        let mut d = sample_usb();
        d.is_system_or_boot = true;
        assert!(validate_usb_target(&d, MIN_USB_SIZE_BYTES).is_err());
    }

    #[test]
    fn blocks_c_drive_letter_including_padded_lowercase() {
        for letter in ["C:", " c "] {
            let mut d = sample_usb();
            d.drive_letters = vec![letter.into()];
            assert!(validate_usb_target(&d, MIN_USB_SIZE_BYTES).is_err());
        }
    }

    #[test]
    fn blocks_non_usb_bus() {
        let mut d = sample_usb();
        d.bus_type = "NVMe".into();
        assert!(validate_usb_target(&d, MIN_USB_SIZE_BYTES).is_err());
    }

    #[test]
    fn blocks_too_small_stick() {
        let mut d = sample_usb();
        d.size_bytes = 4 * GIB;
        assert!(validate_usb_target(&d, MIN_USB_SIZE_BYTES).is_err());
    }

    #[test]
    fn blocks_source_files_stored_on_the_target_drive() {
        let dir = TestDir::new("safety_source");
        let file = dir.0.join("setup.exe");
        std::fs::write(&file, b"x").unwrap();
        let disk = storage_device_of(&file).expect("temp folder must be on a physical disk");
        assert_eq!(disk.DeviceType, FILE_DEVICE_DISK);

        // Same physical disk -> blocked, even though the letter known from the scan is different.
        let mut d = sample_usb();
        (d.disk_number, d.drive_letters) = (disk.DeviceNumber, vec!["Q:".into()]);
        let err = ensure_not_on_target(&d, &file, "Custom installer 'Tool'")
            .unwrap_err()
            .to_string();
        assert!(err.contains("Custom installer 'Tool'") && err.contains("NOT formatted"));

        // Another physical disk -> allowed.
        d.disk_number += 1;
        assert!(ensure_not_on_target(&d, &file, "Custom installer 'Tool'").is_ok());
    }

    #[test]
    fn source_check_falls_back_to_drive_letters_when_the_disk_is_unknown() {
        let mut d = sample_usb();
        // No such volume, so Windows cannot resolve a disk number.
        let letter = (b'A'..=b'Z')
            .map(char::from)
            .find(|c| !Path::new(&format!("{c}:\\")).exists())
            .expect("a free drive letter");
        let file = format!("{}:\\apps\\setup.exe", letter.to_ascii_lowercase());
        d.drive_letters = vec![format!("{letter}:")];
        assert!(ensure_not_on_target(&d, Path::new(&file), "File").is_err());
        d.drive_letters.clear();
        assert!(ensure_not_on_target(&d, Path::new(&file), "File").is_ok());
    }
}
