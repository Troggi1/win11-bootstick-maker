//! Smoothed transfer rate (MB/s) and remaining-time (ETA) estimator for USB copy & verify phases.
//!
//! Windows buffers early USB writes into RAM cache, causing raw instantaneous speeds during the
//! first few seconds to read artificially high (150–400 MB/s on a 20 MB/s flash drive). This
//! estimator suppresses ETA display during a short warm-up window (default 5 seconds) and uses an
//! exponentially weighted moving average (EWMA, ~10 s time constant) over recent progress samples.

/// Default warm-up period before showing speed/ETA so initial OS write-cache bursts settle.
pub const DEFAULT_WARMUP_SECS: f64 = 5.0;

/// Smoothing window (seconds) for the EWMA throughput filter.
const EWMA_TAU_SECS: f64 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransferProgress {
    pub bytes_done: u64,
    pub bytes_total: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransferEstimate {
    pub bytes_per_sec: f64,
    pub eta_secs: u64,
}

impl TransferEstimate {
    pub fn mb_per_sec(&self) -> f64 {
        self.bytes_per_sec / (1024.0 * 1024.0)
    }
}

#[derive(Debug, Clone)]
pub struct TransferRateEstimator {
    warmup_secs: f64,
    phase_start_secs: Option<f64>,
    last_secs: Option<f64>,
    last_bytes: u64,
    bytes_total: u64,
    ewma_bps: Option<f64>,
}

impl Default for TransferRateEstimator {
    fn default() -> Self {
        Self::new(DEFAULT_WARMUP_SECS)
    }
}

impl TransferRateEstimator {
    pub fn new(warmup_secs: f64) -> Self {
        Self {
            warmup_secs,
            phase_start_secs: None,
            last_secs: None,
            last_bytes: 0,
            bytes_total: 0,
            ewma_bps: None,
        }
    }

    pub fn reset(&mut self) {
        self.phase_start_secs = None;
        self.last_secs = None;
        self.last_bytes = 0;
        self.bytes_total = 0;
        self.ewma_bps = None;
    }

    /// Feeds a new `(elapsed_secs, TransferProgress)` observation and returns the smoothed
    /// speed + ETA once the warm-up period has elapsed.
    pub fn update(&mut self, now_secs: f64, progress: TransferProgress) -> Option<TransferEstimate> {
        if progress.bytes_total == 0 {
            self.reset();
            return None;
        }

        // Automatically reset when a new transfer phase starts (different total or byte counter reset)
        let phase_changed =
            self.bytes_total != progress.bytes_total || progress.bytes_done < self.last_bytes;
        if phase_changed || self.phase_start_secs.is_none() {
            self.phase_start_secs = Some(now_secs);
            self.last_secs = Some(now_secs);
            self.last_bytes = progress.bytes_done;
            self.bytes_total = progress.bytes_total;
            self.ewma_bps = None;
            return None;
        }

        let start = self.phase_start_secs.unwrap_or(now_secs);
        let prev_t = self.last_secs.unwrap_or(now_secs);
        let dt = now_secs - prev_t;
        let dbytes = progress.bytes_done.saturating_sub(self.last_bytes);

        if dt >= 0.2 && dbytes > 0 {
            let inst_bps = dbytes as f64 / dt;
            let alpha = 1.0 - (-dt / EWMA_TAU_SECS).exp();
            self.ewma_bps = Some(match self.ewma_bps {
                Some(prev) => prev + alpha * (inst_bps - prev),
                None => inst_bps,
            });
            self.last_secs = Some(now_secs);
            self.last_bytes = progress.bytes_done;
        }

        let elapsed = now_secs - start;
        if elapsed < self.warmup_secs {
            return None;
        }

        let bps = self.ewma_bps.filter(|&v| v > 1.0).or_else(|| {
            if elapsed > 0.0 && progress.bytes_done > 0 {
                Some(progress.bytes_done as f64 / elapsed)
            } else {
                None
            }
        })?;

        let remaining_bytes = progress.bytes_total.saturating_sub(progress.bytes_done);
        let eta_secs = (remaining_bytes as f64 / bps).ceil() as u64;
        Some(TransferEstimate {
            bytes_per_sec: bps,
            eta_secs,
        })
    }
}

/// Formats a duration in seconds compactly, e.g. `"42s"`, `"3m 15s"`, or `"1h 05m"`.
pub fn format_duration_compact(secs: u64) -> String {
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        let m = secs / 60;
        let s = secs % 60;
        format!("{m}m {s:02}s")
    } else {
        let h = secs / 3600;
        let m = (secs % 3600) / 60;
        format!("{h}h {m:02}m")
    }
}

/// Formats a smoothed transfer estimate as e.g. `"18.4 MB/s · ~4m 15s remaining for this step"`.
pub fn format_transfer_estimate(est: &TransferEstimate) -> String {
    format!(
        "{:.1} MB/s · ~{} remaining for this step",
        est.mb_per_sec(),
        format_duration_compact(est.eta_secs)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suppresses_eta_during_warmup_then_reports_steady_speed() {
        let mut est = TransferRateEstimator::default();
        let total = 1000 * 1024 * 1024; // 1000 MiB
        let rate = 20 * 1024 * 1024; // 20 MiB/s

        // First 4 seconds: suppressed (warm-up)
        assert!(est
            .update(0.0, TransferProgress { bytes_done: 0, bytes_total: total })
            .is_none());
        assert!(est
            .update(2.0, TransferProgress { bytes_done: 2 * rate, bytes_total: total })
            .is_none());
        assert!(est
            .update(4.5, TransferProgress { bytes_done: 90 * 1024 * 1024, bytes_total: total })
            .is_none());

        // At 6 seconds: warm-up complete, speed ~20 MB/s, ~44s remaining
        let out = est
            .update(6.0, TransferProgress { bytes_done: 6 * rate, bytes_total: total })
            .expect("estimate should appear after warm-up");
        assert!((out.mb_per_sec() - 20.0).abs() < 0.5, "got {}", out.mb_per_sec());
        assert!((43..=46).contains(&out.eta_secs), "got {}", out.eta_secs);
    }

    #[test]
    fn smooths_initial_cache_burst_and_resets_on_new_phase() {
        let mut est = TransferRateEstimator::default();
        let total = 2000 * 1024 * 1024;
        let mib = 1024 * 1024;

        // Initial 1s burst at 200 MB/s, followed by steady 20 MB/s
        est.update(0.0, TransferProgress { bytes_done: 0, bytes_total: total });
        est.update(1.0, TransferProgress { bytes_done: 200 * mib, bytes_total: total });
        let mut done = 200 * mib;
        let mut last = None;
        for sec in 2..=30 {
            done += 20 * mib;
            last = est.update(
                sec as f64,
                TransferProgress {
                    bytes_done: done,
                    bytes_total: total,
                },
            );
        }
        let settled = last.expect("settled estimate expected");
        assert!(
            settled.mb_per_sec() < 35.0 && settled.mb_per_sec() > 18.0,
            "EWMA should have damped the early burst: {:.1} MB/s",
            settled.mb_per_sec()
        );

        // Starting a new phase with a different total must reset cleanly into warm-up
        assert!(est
            .update(
                31.0,
                TransferProgress {
                    bytes_done: 10 * mib,
                    bytes_total: 500 * mib
                }
            )
            .is_none());
    }

    #[test]
    fn formats_durations_and_estimates_cleanly() {
        assert_eq!(format_duration_compact(42), "42s");
        assert_eq!(format_duration_compact(195), "3m 15s");
        assert_eq!(format_duration_compact(3900), "1h 05m");

        let est = TransferEstimate {
            bytes_per_sec: 18.4 * 1024.0 * 1024.0,
            eta_secs: 255,
        };
        assert_eq!(
            format_transfer_estimate(&est),
            "18.4 MB/s · ~4m 15s remaining for this step"
        );
    }
}
