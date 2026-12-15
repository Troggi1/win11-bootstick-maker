use bootstick_core::model::config::SetupConfig;
use std::path::{Path, PathBuf};

pub const PROGRAM_DATA_DIR: &str = r"C:\ProgramData\Bootstick";

#[derive(Debug, Clone)]
pub struct AgentPaths {
    pub config_path: PathBuf,
    pub usb_bootstick_dir: Option<PathBuf>,
    pub work_dir: PathBuf,
}

fn scan_usb(pred: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    ('D'..='Z')
        .map(|l| PathBuf::from(format!("{l}:\\bootstick")))
        .find(|d| pred(d))
}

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

pub fn find_usb_bootstick_dir() -> Option<PathBuf> {
    scan_usb(|d| d.join("bootstick-config.json").is_file())
}

pub fn matching_usb_dir(preferred: Option<PathBuf>, build_id: &str) -> Option<PathBuf> {
    preferred
        .filter(|d| {
            !d.to_string_lossy().eq_ignore_ascii_case(PROGRAM_DATA_DIR)
                && has_build_marker(d, build_id)
        })
        .or_else(|| scan_usb(|d| has_build_marker(d, build_id)))
}

fn has_build_marker(dir: &Path, build_id: &str) -> bool {
    let id = match build_id.trim() {
        "" => "default",
        s => s,
    };
    dir.join(format!("build-{id}.marker")).is_file()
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
        let (a, b) = (base.join("this\\bootstick"), base.join("old\\bootstick"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("build-bsm-new.marker"), "bsm-new").unwrap();
        std::fs::write(b.join("build-bsm-old.marker"), "bsm-old").unwrap();
        assert!(has_build_marker(&a, "bsm-new") && !has_build_marker(&b, "bsm-new"));
        assert_eq!(
            matching_usb_dir(Some(a.clone()), "bsm-new"),
            Some(a.clone())
        );
        assert_ne!(matching_usb_dir(Some(b.clone()), "bsm-new"), Some(b));
        std::fs::write(a.join("build-default.marker"), "").unwrap();
        assert!(has_build_marker(&a, "  "));
        let _ = std::fs::remove_dir_all(&base);
    }
}
