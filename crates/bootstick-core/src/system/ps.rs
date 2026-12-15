//! Safe PowerShell invocation helpers with UTF-8 output encoding, environment-variable
//! argument passing, timeouts/cancellation, and resilient JSON stdout parsing.

use std::ffi::OsStr;
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde::de::{Deserialize, DeserializeOwned, Deserializer};

use crate::error::{BootstickError, Result};
use crate::system::{hidden_command, run_with_timeout};

/// Empty environment-variable slice for PowerShell calls that require no inputs.
pub const NO_ENV: &[(&str, &str)] = &[];

/// Serde deserializer for PowerShell `ConvertTo-Json` fields that emit either a JSON
/// array (`["C", "D"]`), a single string (`"C"`), or `null` depending on item count.
pub fn deserialize_string_or_vec<'de, D: Deserializer<'de>>(
    d: D,
) -> std::result::Result<Vec<String>, D::Error> {
    #[derive(serde::Deserialize)]
    #[serde(untagged)]
    enum V {
        Many(Vec<String>),
        One(String),
    }
    Ok(match Option::<V>::deserialize(d)? {
        Some(V::Many(v)) => v,
        Some(V::One(s)) if !s.trim().is_empty() => vec![s],
        _ => Vec::new(),
    })
}

fn ps_err(cmd: &str, code: Option<i32>, details: String) -> BootstickError {
    BootstickError::ExternalCommandFailed {
        command: cmd.into(),
        code,
        details,
    }
}

/// Builds a hidden `powershell.exe -Command` invocation with UTF-8 stdout encoding and all dynamic
/// values passed via environment variables (`$env:NAME`).
pub fn command<K: AsRef<OsStr>, V: AsRef<OsStr>>(script: &str, env_vars: &[(K, V)]) -> Command {
    let s = format!("[Console]::OutputEncoding=[System.Text.Encoding]::UTF8;$OutputEncoding=[System.Text.Encoding]::UTF8;\n{script}");
    let mut cmd = hidden_command("powershell.exe");
    cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &s]);
    for (k, v) in env_vars {
        cmd.env(k, v);
    }
    cmd
}

/// Executes a PowerShell script cleanly with UTF-8 stdout encoding and all dynamic values passed
/// via environment variables (`$env:NAME`), eliminating codepage corruption and shell-escaping bugs.
pub fn run<K: AsRef<OsStr>, V: AsRef<OsStr>>(script: &str, env: &[(K, V)]) -> Result<String> {
    let o = command(script, env).output()?;
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    if !o.status.success() {
        return Err(ps_err(
            "powershell",
            o.status.code(),
            format!("{out}\n{}", String::from_utf8_lossy(&o.stderr))
                .trim()
                .into(),
        ));
    }
    Ok(out)
}

/// Executes a PowerShell script with a strict timeout and optional cancellation flag, killing
/// the whole process tree if cancelled or timed out.
pub fn run_with_timeout_cancel<K: AsRef<OsStr>, V: AsRef<OsStr>>(
    script: &str,
    env: &[(K, V)],
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> Result<String> {
    let out = run_with_timeout(command(script, env), timeout, cancel);
    if out.cancelled {
        return Err(BootstickError::UsbOperationFailed(
            "Operation cancelled by user.".into(),
        ));
    }
    if out.timed_out {
        let s = timeout.as_secs();
        let lbl = if s < 60 {
            format!("{s} seconds")
        } else {
            format!("{} minutes", s / 60)
        };
        return Err(ps_err(
            "powershell",
            None,
            format!("Timed out after {lbl}."),
        ));
    }
    if !out.success() {
        return Err(ps_err("powershell", out.exit_code, out.combined_output()));
    }
    Ok(out.stdout)
}

/// Executes a PowerShell script and deserializes its JSON output (picking the last valid JSON
/// object/array line if surrounding commands wrote harmless status text).
pub fn run_json<T: DeserializeOwned, K: AsRef<OsStr>, V: AsRef<OsStr>>(
    script: &str,
    env: &[(K, V)],
) -> Result<T> {
    parse_json_stdout(&run(script, env)?)
}

/// Like [`run_json`], but kills the whole PowerShell process tree once `timeout` elapses
/// (for long-running steps such as Windows Update driver installation).
pub fn run_json_with_timeout<T: DeserializeOwned, K: AsRef<OsStr>, V: AsRef<OsStr>>(
    script: &str,
    env: &[(K, V)],
    timeout: Duration,
) -> Result<T> {
    parse_json_stdout(&run_with_timeout_cancel(script, env, timeout, None)?)
}

/// Parses JSON from PowerShell stdout, stripping any leading UTF-8 BOM and falling back to
/// the last line that parses as a JSON object or array if non-JSON noise lines surround it.
pub fn parse_json_stdout<T: DeserializeOwned>(stdout: &str) -> Result<T> {
    let t = stdout.trim().trim_start_matches('\u{feff}');
    if let Ok(v) = serde_json::from_str::<T>(t) {
        return Ok(v);
    }
    // Fallback: last line that parses as a JSON object or array (skips leading/trailing status text).
    if let Some(v) = t
        .lines()
        .rev()
        .map(str::trim)
        .filter(|l| l.starts_with('{') || l.starts_with('['))
        .find_map(|l| serde_json::from_str::<T>(l).ok())
    {
        return Ok(v);
    }
    Err(ps_err(
        "powershell (json)",
        Some(0),
        format!("Expected JSON output, got: {t}"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Debug, Deserialize, PartialEq, Eq)]
    struct Echo {
        val: String,
    }

    #[test]
    fn passes_special_characters_safely_via_env_and_parses_json() {
        let tricky = "Ümläute & ß — O'Reilly's `$(Calc)` & \"Quotes\"";
        let parsed: Echo = run_json(
            r#"[PSCustomObject]@{ val = $env:BOOTSTICK_TEST_VAL } | ConvertTo-Json -Compress"#,
            &[("BOOTSTICK_TEST_VAL", tricky)],
        )
        .unwrap();
        assert_eq!(parsed.val, tricky);
    }

    #[test]
    fn parse_json_stdout_ignores_bom_and_surrounding_noise_lines() {
        let parsed: Echo =
            parse_json_stdout("\u{feff}Starting...\r\n{\"val\":\"ok\"}\r\n[INFO] Done\r\n")
                .unwrap();
        assert_eq!(parsed.val, "ok");
    }
}
