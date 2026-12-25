//! Discovery of `bootstick-config.json`, the local `ProgramData` working directory,
//! and the matching USB `\bootstick\` directory across drive-letter shifts.

use bootstick_core::model::config::SetupConfig;
use std::path::{Path, PathBuf};

/// Local working directory on the installed Windows system where the agent,
/// configuration copy, state, logs, and reports live.
pub const PROGRAM_DATA_DIR: &str = r"C:\ProgramData\Bootstick";

/// Resolved filesystem locations used by the agent during `specialize` and `first-logon`.
#[derive(Debug, Clone)]
pub struct AgentPaths {
    pub config_path: PathBuf,
    pub usb_bootstick_dir: Option<PathBuf>,
    pub work_dir: PathBuf,
}

impl AgentPaths {
    /// `false` when it was opened from the stick (or in a test).
    pub fn on_this_pc(&self) -> bool {
        self.work_dir
            .to_string_lossy()
            .eq_ignore_ascii_case(PROGRAM_DATA_DIR)
    }
}

fn scan_usb(pred: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    ('D'..='Z')
        .map(|l| PathBuf::from(format!("{l}:\\bootstick")))
        .find(|d| pred(d))
}

/// Locates the configuration and optional USB `\bootstick\` directory regardless of drive letter shifts.
pub fn discover_paths(explicit: Option<&Path>) -> Result<AgentPaths, String> {
    let default_work = PathBuf::from(PROGRAM_DATA_DIR);
    if let Some(cfg) = explicit {
        if !cfg.is_file() {
            return Err(format!(
                "Specified configuration file not found: {}",
                cfg.display()
            ));
        }
        let abs = std::path::absolute(cfg).unwrap_or_else(|_| cfg.to_path_buf());
        let parent = abs
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf);
        // When pointing directly at ProgramData, still scan USB drives for the stick; otherwise
        // prefer the explicit config's folder first and let `matching_usb_dir` verify the build marker.
        let is_pd = parent
            .as_deref()
            .is_some_and(|p| p.to_string_lossy().eq_ignore_ascii_case(PROGRAM_DATA_DIR));
        let usb = if is_pd {
            find_usb_bootstick_dir()
        } else {
            parent.clone().or_else(find_usb_bootstick_dir)
        };
        return Ok(AgentPaths {
            config_path: abs,
            usb_bootstick_dir: usb,
            work_dir: parent.unwrap_or(default_work),
        });
    }
    let usb = find_usb_bootstick_dir();
    let local = default_work.join("bootstick-config.json");
    if local.is_file() {
        return Ok(AgentPaths {
            config_path: local,
            usb_bootstick_dir: usb,
            work_dir: default_work,
        });
    }
    if let Some(dir) = usb {
        let cfg = dir.join("bootstick-config.json");
        if cfg.is_file() {
            return Ok(AgentPaths {
                config_path: cfg,
                usb_bootstick_dir: Some(dir),
                work_dir: default_work,
            });
        }
    }
    Err("Could not find C:\\ProgramData\\Bootstick\\bootstick-config.json or any USB drive containing \\bootstick\\bootstick-config.json.".into())
}

/// Scans drive letters `D:` through `Z:` for `\bootstick\bootstick-config.json` (any Bootstick).
/// Only used to find a config at all; see [`matching_usb_dir`] before reading from or sanitizing the stick.
pub fn find_usb_bootstick_dir() -> Option<PathBuf> {
    scan_usb(|d| d.join("bootstick-config.json").is_file())
}

/// Returns the `\bootstick\` directory of the stick this setup was built from (identified by its
/// `build-<id>.marker`), so the agent never reads from or sanitizes an older Bootstick that also
/// happens to be plugged in (and never mistakes `C:\ProgramData\Bootstick` for the USB stick).
/// Prefers `preferred` if it matches, otherwise scans `D:` through `Z:`.
pub fn matching_usb_dir(preferred: Option<PathBuf>, build_id: &str) -> Option<PathBuf> {
    preferred
        .filter(|d| {
            !d.to_string_lossy().eq_ignore_ascii_case(PROGRAM_DATA_DIR)
                && has_build_marker(d, build_id)
        })
        .or_else(|| scan_usb(|d| has_build_marker(d, build_id)))
}

/// Same fallback as the specialize command in `autounattend.xml` (`"default"` for an empty `build_id`).
fn has_build_marker(dir: &Path, build_id: &str) -> bool {
    let id = match build_id.trim() {
        "" => "default",
        s => s,
    };
    dir.join(format!("build-{id}.marker")).is_file()
}

/// Loads and deserializes `SetupConfig` from the resolved `paths.config_path`.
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
        let (a, b) = (base.join("this\\bootstick"), base.join("old\\bootstick"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("build-bsm-new.marker"), "bsm-new").unwrap();
        std::fs::write(b.join("build-bsm-old.marker"), "bsm-old").unwrap();

        assert!(has_build_marker(&a, "bsm-new"));
        assert!(!has_build_marker(&b, "bsm-new"));
        assert_eq!(
            matching_usb_dir(Some(a.clone()), "bsm-new"),
            Some(a.clone())
        );
        // A different (older) stick passed in is rejected
        assert_ne!(matching_usb_dir(Some(b.clone()), "bsm-new"), Some(b));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn empty_build_id_falls_back_to_default_marker() {
        let base =
            std::env::temp_dir().join(format!("bootstick_locator_default_{}", std::process::id()));
        let dir = base.join("bootstick");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("build-default.marker"), "").unwrap();

        // Empty/whitespace build_id falls back to "default", matching the specialize command
        assert!(has_build_marker(&dir, "  "));

        let _ = std::fs::remove_dir_all(&base);
    }
}
