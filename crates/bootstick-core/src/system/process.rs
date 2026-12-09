use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::system::hidden_command;

/// Result of executing an external process with bounded timeout and optional cancellation.
#[derive(Debug, Clone)]
pub struct ProcessOutcome {
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub cancelled: bool,
    pub stdout: String,
    pub stderr: String,
}

impl ProcessOutcome {
    pub fn success(&self) -> bool {
        !self.timed_out && !self.cancelled && self.exit_code == Some(0)
    }

    pub fn combined_output(&self) -> String {
        format!("{} {}", self.stdout, self.stderr).trim().to_string()
    }
}

/// Executes a command with a strict timeout and optional cancellation flag, killing the entire
/// Windows process tree (`taskkill /PID <id> /T /F`) on timeout or cancellation, and bounding
/// post-exit pipe draining so inherited stdout/stderr handles can never deadlock.
pub fn run_with_timeout(
    mut cmd: Command,
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> ProcessOutcome {
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return ProcessOutcome {
                exit_code: None,
                timed_out: false,
                cancelled: false,
                stdout: String::new(),
                stderr: format!("Failed to start process: {e}"),
            };
        }
    };

    let pid = child.id();
    let (out_tx, out_rx) = std::sync::mpsc::channel();
    if let Some(mut s) = child.stdout.take() {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = s.read_to_end(&mut buf);
            let _ = out_tx.send(String::from_utf8_lossy(&buf).to_string());
        });
    } else {
        let _ = out_tx.send(String::new());
    }

    let (err_tx, err_rx) = std::sync::mpsc::channel();
    if let Some(mut s) = child.stderr.take() {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = s.read_to_end(&mut buf);
            let _ = err_tx.send(String::from_utf8_lossy(&buf).to_string());
        });
    } else {
        let _ = err_tx.send(String::new());
    }

    let start = Instant::now();
    let mut timed_out = false;
    let mut cancelled = false;
    let mut exit_code = None;

    loop {
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            cancelled = true;
            kill_process_tree(pid, &mut child);
            break;
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                exit_code = status.code();
                break;
            }
            Ok(None) => {
                if start.elapsed() >= timeout {
                    timed_out = true;
                    kill_process_tree(pid, &mut child);
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(_) => break,
        }
    }

    if timed_out || cancelled {
        return ProcessOutcome {
            exit_code: None,
            timed_out,
            cancelled,
            stdout: String::new(),
            stderr: if cancelled {
                "Cancelled".into()
            } else {
                "Timeout".into()
            },
        };
    }

    // Bound post-exit pipe draining so child processes that inherit handles cannot deadlock.
    let stdout = out_rx.recv_timeout(Duration::from_secs(8)).unwrap_or_default();
    let stderr = err_rx.recv_timeout(Duration::from_secs(2)).unwrap_or_default();

    ProcessOutcome {
        exit_code,
        timed_out: false,
        cancelled: false,
        stdout,
        stderr,
    }
}

fn kill_process_tree(pid: u32, child: &mut std::process::Child) {
    #[cfg(windows)]
    {
        let _ = hidden_command("taskkill.exe")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .output();
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn runs_command_and_captures_output() {
        let mut cmd = hidden_command("cmd.exe");
        cmd.args(["/C", "echo bootstick-ok"]);
        let out = run_with_timeout(cmd, Duration::from_secs(10), None);
        assert!(out.success());
        assert!(out.stdout.contains("bootstick-ok"));
    }

    #[cfg(windows)]
    #[test]
    fn cancels_running_process_when_flag_is_set() {
        let cancel = AtomicBool::new(true);
        let mut cmd = hidden_command("cmd.exe");
        cmd.args(["/C", "ping -n 10 127.0.0.1 >nul"]);
        let out = run_with_timeout(cmd, Duration::from_secs(10), Some(&cancel));
        assert!(out.cancelled);
        assert!(!out.success());
    }
}
