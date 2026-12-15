use crate::error::{BootstickError, Result};
use crate::usb::discovery::UsbDriveInfo;
use crate::usb::{to_gib, GIB};

pub const MIN_USB_SIZE_BYTES: u64 = 7 * GIB;

fn norm_letter(raw: &str) -> String {
    raw.trim()
        .trim_end_matches(['\\', ':'])
        .to_ascii_uppercase()
}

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

    #[test]
    fn validates_and_blocks_unsafe_usb_targets() {
        let base = UsbDriveInfo {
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
        };
        assert!(validate_usb_target(&base, MIN_USB_SIZE_BYTES).is_ok());
        for mutate in [
            |d: &mut UsbDriveInfo| d.is_system_or_boot = true,
            |d: &mut UsbDriveInfo| d.drive_letters = vec!["C:".into()],
            |d: &mut UsbDriveInfo| d.drive_letters = vec![" c ".into()],
            |d: &mut UsbDriveInfo| d.bus_type = "NVMe".into(),
            |d: &mut UsbDriveInfo| d.size_bytes = 4 * GIB,
        ] {
            let mut d = base.clone();
            mutate(&mut d);
            assert!(validate_usb_target(&d, MIN_USB_SIZE_BYTES).is_err());
        }
    }
}
