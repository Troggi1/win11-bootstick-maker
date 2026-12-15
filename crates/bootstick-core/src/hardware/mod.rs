//! Hardware detection, DriverStore backup/export via `pnputil`, and Device Manager problem-device
//! inspection.

pub mod detector;
pub mod drivers;
pub mod pnp_check;

pub use detector::{detect_hardware, detect_pc_identity};
pub use drivers::{
    export_drivers, export_drivers_for_categories, measure_driver_export_bytes, DriverExportResult,
};
