//! Subprocess runner with bounded timeout, cooperative cancellation, and full
//! Windows process-tree teardown.

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use crate::system::hidden_command;

/// Result of executing an external process with bounded timeout and optional cancellation.
#[derive(Debug, Clone, Default)]
pub struct ProcessOutcome {
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub cancelled: bool,
    pub stdout: String,
    pub stderr: String,
}

impl ProcessOutcome {
    /// Returns `true` if the process exited cleanly with status code `0` without timing out
    /// or being cancelled.
    pub fn success(&self) -> bool {
        !self.timed_out && !self.cancelled && self.exit_code == Some(0)
    }

    /// Returns trimmed stdout and stderr concatenated with a newline for error reporting.
    pub fn combined_output(&self) -> String {
        format!("{}\n{}", self.stdout, self.stderr).trim().into()
    }
}

fn spawn_pipe_reader<R: Read + Send + 'static>(pipe: Option<R>) -> Receiver<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    if let Some(mut s) = pipe {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = s.read_to_end(&mut buf);
            let _ = tx.send(String::from_utf8_lossy(&buf).into_owned());
        });
    } else {
        let _ = tx.send(String::new());
    }
    rx
}

/// Executes a command with a strict timeout and optional cancellation flag, killing the entire
/// Windows process tree (`taskkill /PID <id> /T /F`) on timeout or cancellation, redirecting
/// stdin to null so child prompts cannot hang, and bounding post-exit pipe draining so inherited
/// stdout/stderr handles can never deadlock.
pub fn run_with_timeout(
    mut cmd: Command,
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> ProcessOutcome {
    if cancel.is_some_and(|f| f.load(Ordering::Relaxed)) {
        return ProcessOutcome {
            cancelled: true,
            stderr: "Cancelled".into(),
            ..Default::default()
        };
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return ProcessOutcome {
                stderr: format!("Failed to start process: {e}"),
                ..Default::default()
            }
        }
    };
    let (pid, out_rx, err_rx, start, mut outcome) = (
        child.id(),
        spawn_pipe_reader(child.stdout.take()),
        spawn_pipe_reader(child.stderr.take()),
        Instant::now(),
        ProcessOutcome::default(),
    );
    loop {
        if cancel.is_some_and(|f| f.load(Ordering::Relaxed)) {
            (outcome.cancelled, outcome.stderr) = (true, "Cancelled".into());
            kill_process_tree(pid, &mut child);
            return outcome;
        }
        match child.try_wait() {
            Ok(Some(s)) => {
                outcome.exit_code = s.code();
                break;
            }
            Ok(None) if start.elapsed() >= timeout => {
                (outcome.timed_out, outcome.stderr) = (true, "Timeout".into());
                kill_process_tree(pid, &mut child);
                return outcome;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(200)),
            Err(e) => {
                outcome.stderr = format!("Failed waiting for process: {e}");
                kill_process_tree(pid, &mut child);
                return outcome;
            }
        }
    }
    // Bound post-exit pipe draining so child processes that inherit handles cannot deadlock.
    outcome.stdout = out_rx
        .recv_timeout(Duration::from_secs(8))
        .unwrap_or_default();
    outcome.stderr = err_rx
        .recv_timeout(Duration::from_secs(2))
        .unwrap_or_default();
    outcome
}

fn kill_process_tree(pid: u32, child: &mut std::process::Child) {
    let _ = hidden_command("taskkill.exe")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .output();
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_command_and_captures_output() {
        let mut cmd = hidden_command("cmd.exe");
        cmd.args(["/C", "echo bootstick-ok"]);
        let out = run_with_timeout(cmd, Duration::from_secs(10), None);
        assert!(out.success());
        assert!(out.stdout.contains("bootstick-ok"));
    }

    #[test]
    fn cancels_running_process_when_flag_is_set_mid_flight() {
        let cancel = std::sync::Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(250));
            flag.store(true, Ordering::Relaxed);
        });
        let mut cmd = hidden_command("cmd.exe");
        cmd.args(["/C", "ping -n 10 127.0.0.1 >nul"]);
        let out = run_with_timeout(cmd, Duration::from_secs(10), Some(&cancel));
        assert!(out.cancelled);
        assert!(!out.success());
    }

    #[test]
    fn cancels_immediately_when_flag_already_set() {
        let cancel = AtomicBool::new(true);
        let mut cmd = hidden_command("cmd.exe");
        cmd.args(["/C", "ping -n 10 127.0.0.1 >nul"]);
        let out = run_with_timeout(cmd, Duration::from_secs(10), Some(&cancel));
        assert!(out.cancelled);
        assert!(!out.success());
    }
}
