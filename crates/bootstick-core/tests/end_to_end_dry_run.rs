//! End-to-end integration tests for host hardware detection and dry-run bootstick assembly.

use std::fs;
use std::sync::atomic::AtomicBool;

use bootstick_core::catalog::CatalogBundle;
use bootstick_core::hardware::detect_hardware;
use bootstick_core::model::config::{DriverExportMode, SetupConfig};
use bootstick_core::model::os::TargetOs;
use bootstick_core::model::software::{CustomSoftwareItem, CustomSoftwareSource};
use bootstick_core::model::windows::AccountMode;
use bootstick_core::usb::{build_bootstick, BuildTarget};

#[cfg(windows)]
#[test]
fn hardware_detection_runs_without_error() {
    let hw = detect_hardware().expect("Hardware detection must succeed on Windows");
    assert!(!hw.cpu.name.is_empty());
    assert!(hw.total_memory_gb > 0.5);
    assert!(hw.cpu.logical_cores >= 1);
    assert!(!hw.recommended_drivers.is_empty());
    assert!(hw.recommended_drivers.iter().all(|d| d.default_selected));
}

#[test]
fn dry_run_end_to_end_win11() {
    let catalogs = CatalogBundle::load().expect("Catalogs must load");
    let base = std::env::temp_dir().join(format!("bootstick_e2e_win11_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();

    // Create a dummy local installer to verify staging onto the stick.
    let installer = base.join("my_custom_tool.exe");
    fs::write(&installer, b"MZ-DUMMY-INSTALLER").unwrap();

    let mut cfg = SetupConfig::default_recommended(&catalogs);
    cfg.driver_export = DriverExportMode::None;
    cfg.windows.computer_name = "TEST-PC-01".into();
    cfg.windows.edition_id = Some("Professional".into());
    cfg.windows.account_mode = AccountMode::LocalAccount {
        username: "Tester".into(),
        display_name: "Test User".into(),
        password: String::new(),
        require_password_change_at_next_login: false,
    };
    cfg.custom_software.push(CustomSoftwareItem {
        id: "custom_1".into(),
        name: "My Tool".into(),
        source: CustomSoftwareSource::LocalInstaller {
            source_path: installer,
            staged_filename: "my_custom_tool.exe".into(),
        },
        silent_args: "/S".into(),
        interactive_fallback: true,
    });

    let cancel = AtomicBool::new(false);
    let mut stages = Vec::new();
    let summary = build_bootstick(
        &cfg,
        &catalogs,
        &BuildTarget::DryRunFolder {
            output_dir: base.join("output"),
        },
        &cancel,
        |p| stages.push(p.stage),
    )
    .expect("Dry-Run build must succeed");

    assert!(summary.is_dry_run);
    assert!(summary.html_guide_path.is_file());
    assert!(stages.iter().any(|s| s == "Done"));
    for rel in [
        "autounattend.xml",
        "sources/ei.cfg",
        "bootstick/bootstick-config.json",
        "bootstick/stage.cmd",
        "bootstick/installers/my_custom_tool.exe",
    ] {
        assert!(summary.root.join(rel).is_file(), "missing {rel}");
    }

    // Verify config roundtrip and build_id marker.
    let reloaded =
        SetupConfig::load_from_file(&summary.root.join("bootstick/bootstick-config.json"))
            .expect("Generated config JSON must parse cleanly");
    assert_eq!(reloaded.windows.target_os, TargetOs::Windows11);
    assert_eq!(reloaded.custom_software.len(), 1);
    assert!(summary
        .root
        .join(format!("bootstick/build-{}.marker", reloaded.build_id))
        .is_file());

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn dry_run_aborts_cleanly_when_cancelled() {
    let catalogs = CatalogBundle::load().expect("Catalogs must load");
    let base = std::env::temp_dir().join(format!("bootstick_e2e_cancel_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();

    let mut cfg = SetupConfig::default_recommended(&catalogs);
    cfg.driver_export = DriverExportMode::None;

    let cancel = AtomicBool::new(true);
    let res = build_bootstick(
        &cfg,
        &catalogs,
        &BuildTarget::DryRunFolder {
            output_dir: base.join("cancelled"),
        },
        &cancel,
        |_| {},
    );
    assert!(res.is_err());

    let _ = fs::remove_dir_all(&base);
}
