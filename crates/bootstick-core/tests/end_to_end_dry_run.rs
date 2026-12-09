use std::fs;
use std::sync::atomic::AtomicBool;

use bootstick_core::catalog::CatalogBundle;
use bootstick_core::hardware::detect_hardware;
use bootstick_core::model::config::{DriverExportMode, SetupConfig};
use bootstick_core::model::os::TargetOs;
use bootstick_core::model::software::{CustomSoftwareItem, CustomSoftwareSource};
use bootstick_core::model::windows::AccountMode;
use bootstick_core::usb::{build_bootstick, BuildTarget};

#[test]
fn hardware_detection_runs_without_error() {
    let hw = detect_hardware().expect("Hardware detection must succeed on Windows");
    println!(
        "Detected HW: CPU='{}' ({}C/{}T), RAM={:.1} GB, Board='{} {}', FW={:?}, SecureBoot={:?}, GPUs={:?}, NICs={}",
        hw.cpu.name,
        hw.cpu.physical_cores,
        hw.cpu.logical_cores,
        hw.total_memory_gb,
        hw.motherboard.manufacturer,
        hw.motherboard.product,
        hw.firmware.mode,
        hw.firmware.secure_boot_enabled,
        hw.gpus.iter().map(|g| format!("{} ({} MB)", g.name, g.vram_mb)).collect::<Vec<_>>(),
        hw.network_adapters.len()
    );
    assert!(!hw.cpu.name.is_empty());
    assert!(hw.total_memory_gb > 0.5);
    assert!(hw.cpu.logical_cores >= 1);
    assert!(
        hw.recommended_drivers.len() >= 4,
        "Hardware scan should generate recommended drivers for detected components"
    );
    assert!(hw.recommended_drivers.iter().all(|d| d.default_selected));
}

#[test]
fn dry_run_end_to_end_win11_and_win10() {
    let catalogs = CatalogBundle::load().expect("Catalogs must load");

    for target_os in [TargetOs::Windows11, TargetOs::Windows10] {
        let temp_base = std::env::temp_dir().join(format!(
            "bootstick_e2e_{:?}_{}",
            target_os,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&temp_base);
        fs::create_dir_all(&temp_base).unwrap();

        // Create a dummy local installer to verify staging onto the stick
        let dummy_installer = temp_base.join("my_custom_tool.exe");
        fs::write(&dummy_installer, b"MZ-DUMMY-INSTALLER").unwrap();

        let mut cfg = SetupConfig::default_recommended(&catalogs, target_os);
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
                source_path: dummy_installer.clone(),
                staged_filename: "my_custom_tool.exe".into(),
            },
            silent_args: "/S".into(),
            interactive_fallback: true,
        });

        let out_dir = temp_base.join("output");
        let cancel = AtomicBool::new(false);
        let mut stages = Vec::new();
        let summary = build_bootstick(
            &cfg,
            &catalogs,
            &BuildTarget::DryRunFolder {
                output_dir: out_dir.clone(),
                iso_path: None,
            },
            &cancel,
            |p| stages.push(p.stage),
        )
        .expect("Dry-Run build must succeed");

        assert!(summary.is_dry_run);
        assert!(summary.boot_root.join("autounattend.xml").is_file());
        assert!(summary.boot_root.join("sources/ei.cfg").is_file());
        assert!(summary.data_root.join("bootstick/bootstick-config.json").is_file());
        assert!(summary.data_root.join("bootstick/stage.cmd").is_file());
        assert!(summary.data_root.join("bootstick/installers/my_custom_tool.exe").is_file());
        assert!(summary.html_guide_path.is_file());
        assert!(stages.iter().any(|s| s == "Done"));

        // Verify config roundtrip & build_id marker
        let reloaded =
            SetupConfig::load_from_file(&summary.data_root.join("bootstick/bootstick-config.json"))
                .expect("Generated config JSON must parse cleanly");
        assert_eq!(reloaded.windows.target_os, target_os);
        assert_eq!(reloaded.custom_software.len(), 1);
        assert!(summary
            .data_root
            .join(format!("bootstick/build-{}.marker", reloaded.build_id))
            .is_file());

        // Verify cancellation flag aborts cleanly before doing work
        let cancel_now = AtomicBool::new(true);
        let cancelled = build_bootstick(
            &cfg,
            &catalogs,
            &BuildTarget::DryRunFolder {
                output_dir: temp_base.join("cancelled"),
                iso_path: None,
            },
            &cancel_now,
            |_| {},
        );
        assert!(cancelled.is_err());

        let _ = fs::remove_dir_all(&temp_base);
    }
}
