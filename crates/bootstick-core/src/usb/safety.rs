//! Hard pre-format safety checks that block destructive operations against system,
//! boot, non-USB, or undersized disks.

use crate::error::{BootstickError, Result};
use crate::usb::discovery::UsbDriveInfo;
use crate::usb::{to_gib, GIB};

/// Minimum required USB stick capacity (~7 GiB to accept nominal 8 GB sticks).
pub const MIN_USB_SIZE_BYTES: u64 = 7 * GIB;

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
