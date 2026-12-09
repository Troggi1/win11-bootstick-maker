use std::path::{Path, PathBuf};

use bootstick_core::model::config::SetupConfig;

pub const PROGRAM_DATA_DIR: &str = r"C:\ProgramData\Bootstick";

#[derive(Debug, Clone)]
pub struct AgentPaths {
    pub config_path: PathBuf,
    pub usb_bootstick_dir: Option<PathBuf>,
    pub work_dir: PathBuf,
}

/// Locates the configuration and optional USB `\bootstick\` directory regardless of drive letter shifts.
pub fn discover_paths(explicit_config: Option<&Path>) -> Result<AgentPaths, String> {
    let usb_dir = find_usb_bootstick_dir();
    let work_dir = PathBuf::from(PROGRAM_DATA_DIR);

    if let Some(cfg) = explicit_config {
        if cfg.is_file() {
            return Ok(AgentPaths {
                config_path: cfg.to_path_buf(),
                usb_bootstick_dir: usb_dir.or_else(|| cfg.parent().map(|p| p.to_path_buf())),
                work_dir: cfg
                    .parent()
                    .map(|p| p.to_path_buf())
                    .unwrap_or(work_dir),
            });
        }
        return Err(format!(
            "Specified configuration file not found: {}",
            cfg.display()
        ));
    }

    let local_cfg = work_dir.join("bootstick-config.json");
    if local_cfg.is_file() {
        return Ok(AgentPaths {
            config_path: local_cfg,
            usb_bootstick_dir: usb_dir,
            work_dir,
        });
    }

    if let Some(ref dir) = usb_dir {
        let usb_cfg = dir.join("bootstick-config.json");
        if usb_cfg.is_file() {
            return Ok(AgentPaths {
                config_path: usb_cfg,
                usb_bootstick_dir: Some(dir.clone()),
                work_dir,
            });
        }
    }

    Err("Could not find C:\\ProgramData\\Bootstick\\bootstick-config.json or any USB drive containing \\bootstick\\bootstick-config.json.".into())
}

/// Scans drive letters D: through Z: (and C: last) for `\bootstick\bootstick-config.json`.
pub fn find_usb_bootstick_dir() -> Option<PathBuf> {
    for letter in 'D'..='Z' {
        let candidate = PathBuf::from(format!("{letter}:\\bootstick"));
        if candidate.join("bootstick-config.json").is_file() {
            return Some(candidate);
        }
    }
    None
}

pub fn load_config(paths: &AgentPaths) -> Result<SetupConfig, String> {
    SetupConfig::load_from_file(&paths.config_path)
        .map_err(|e| format!("Failed to load {}: {e}", paths.config_path.display()))
}
