use std::ffi::OsStr;

use serde::de::DeserializeOwned;

use crate::error::{BootstickError, Result};
use crate::system::hidden_command;

/// Executes a PowerShell script cleanly with UTF-8 stdout encoding and all dynamic values passed
/// via environment variables (`$env:NAME`), eliminating codepage corruption and shell-escaping bugs.
pub fn run<K, V>(script: &str, env_vars: &[(K, V)]) -> Result<String>
where
    K: AsRef<OsStr>,
    V: AsRef<OsStr>,
{
    let utf8_script = format!(
        "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; $OutputEncoding = [System.Text.Encoding]::UTF8;\n{script}"
    );
    let mut cmd = hidden_command("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        &utf8_script,
    ]);
    for (k, v) in env_vars {
        cmd.env(k, v);
    }

    let output = cmd.output()?;
    if !output.status.success() {
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let details = format!("{stdout}\n{stderr}").trim().to_string();
        return Err(BootstickError::ExternalCommandFailed {
            command: "powershell".into(),
            code: output.status.code(),
            details,
        });
    }

    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

/// Executes a PowerShell script and deserializes its JSON output (picking the last JSON
/// object/array line if earlier commands wrote harmless status text).
pub fn run_json<T, K, V>(script: &str, env_vars: &[(K, V)]) -> Result<T>
where
    T: DeserializeOwned,
    K: AsRef<OsStr>,
    V: AsRef<OsStr>,
{
    let stdout = run(script, env_vars)?;
    parse_json_stdout(&stdout)
}

pub fn parse_json_stdout<T: DeserializeOwned>(stdout: &str) -> Result<T> {
    let trimmed = stdout.trim();
    if let Ok(parsed) = serde_json::from_str::<T>(trimmed) {
        return Ok(parsed);
    }

    // Fallback: last line that looks like a JSON object or array
    if let Some(json_line) = trimmed
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| l.starts_with('{') || l.starts_with('['))
    {
        return Ok(serde_json::from_str(json_line)?);
    }

    Err(BootstickError::ExternalCommandFailed {
        command: "powershell (json)".into(),
        code: Some(0),
        details: format!("Expected JSON output, got: {trimmed}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Debug, Deserialize, PartialEq, Eq)]
    struct EchoPayload {
        val: String,
    }

    #[cfg(windows)]
    #[test]
    fn passes_special_characters_safely_via_env_and_parses_json() {
        let tricky = "Ümläute & ß — O'Reilly's `$(Calc)` & \"Quotes\"";
        let script = r#"[PSCustomObject]@{ val = $env:BOOTSTICK_TEST_VAL } | ConvertTo-Json -Compress"#;
        let parsed: EchoPayload =
            run_json(script, &[("BOOTSTICK_TEST_VAL", tricky)]).expect("ps::run_json should work");
        assert_eq!(parsed.val, tricky);
    }

    #[test]
    fn parse_json_stdout_ignores_preceding_noise_lines() {
        let raw = "Starting operation...\r\n{\"val\":\"ok\"}\r\n";
        let parsed: EchoPayload = parse_json_stdout(raw).unwrap();
        assert_eq!(parsed.val, "ok");
    }
}
