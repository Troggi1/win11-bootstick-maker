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
                // The explicit config's own folder first; `matching_usb_dir` later verifies the
                // build marker (and only then falls back to scanning drives)
                usb_bootstick_dir: cfg.parent().map(|p| p.to_path_buf()).or(usb_dir),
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

/// Scans drive letters D: through Z: for `\bootstick\bootstick-config.json` (any Bootstick).
/// Only used to find a config at all; see [`matching_usb_dir`] before touching the stick.
pub fn find_usb_bootstick_dir() -> Option<PathBuf> {
    ('D'..='Z')
        .map(|letter| PathBuf::from(format!("{letter}:\\bootstick")))
        .find(|candidate| candidate.join("bootstick-config.json").is_file())
}

/// Returns the `\bootstick\` directory of THE stick this setup was built from (identified by its
/// `build-<id>.marker`), so the agent never reads from or sanitizes an older Bootstick that also
/// happens to be plugged in. Prefers `preferred` if it matches, otherwise scans D: through Z:.
pub fn matching_usb_dir(preferred: Option<PathBuf>, build_id: &str) -> Option<PathBuf> {
    if let Some(dir) = preferred.filter(|d| has_build_marker(d, build_id)) {
        return Some(dir);
    }
    ('D'..='Z')
        .map(|letter| PathBuf::from(format!("{letter}:\\bootstick")))
        .find(|candidate| has_build_marker(candidate, build_id))
}

/// Same fallback as the specialize command in autounattend.xml ("default" for an empty build_id).
fn has_build_marker(bootstick_dir: &Path, build_id: &str) -> bool {
    let id = if build_id.trim().is_empty() {
        "default"
    } else {
        build_id.trim()
    };
    bootstick_dir.join(format!("build-{id}.marker")).is_file()
}

pub fn load_config(paths: &AgentPaths) -> Result<SetupConfig, String> {
    SetupConfig::load_from_file(&paths.config_path)
        .map_err(|e| format!("Failed to load {}: {e}", paths.config_path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_stick_with_the_matching_build_marker_is_used() {
        let base = std::env::temp_dir().join(format!("bootstick_locator_{}", std::process::id()));
        let this_stick = base.join("this").join("bootstick");
        let old_stick = base.join("old").join("bootstick");
        std::fs::create_dir_all(&this_stick).unwrap();
        std::fs::create_dir_all(&old_stick).unwrap();
        std::fs::write(this_stick.join("build-bsm-new.marker"), "bsm-new").unwrap();
        std::fs::write(old_stick.join("build-bsm-old.marker"), "bsm-old").unwrap();

        assert!(has_build_marker(&this_stick, "bsm-new"));
        assert!(!has_build_marker(&old_stick, "bsm-new"));
        assert_eq!(
            matching_usb_dir(Some(this_stick.clone()), "bsm-new"),
            Some(this_stick.clone())
        );
        // A different (older) stick passed in is rejected
        assert_ne!(matching_usb_dir(Some(old_stick.clone()), "bsm-new"), Some(old_stick));

        // Empty build id falls back to "default", like the specialize command
        std::fs::write(this_stick.join("build-default.marker"), "").unwrap();
        assert!(has_build_marker(&this_stick, "  "));

        let _ = std::fs::remove_dir_all(&base);
    }
}
