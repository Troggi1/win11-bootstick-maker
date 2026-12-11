//! Average transfer rate (MB/s) and remaining-time (ETA) estimator for USB copy & verify phases.
//!
//! The displayed speed is the plain average from the start of the phase up to now
//! (`bytes moved / time elapsed`), and the ETA is `bytes still to move / that average`. Unlike
//! an instantaneous or short-window rate this barely moves once a few seconds have passed, so
//! the numbers read calm and professional instead of jumping up and down with every tick.
//!
//! Windows may buffer the very first USB writes in RAM, which would make the first seconds look
//! far faster than the stick really is. The first [`DEFAULT_WARMUP_SECS`] of each phase are
//! therefore left out of the average: the measurement starts at the first sample after the
//! warm-up and nothing is shown until [`MIN_MEASURE_SECS`] of real data has been collected.

/// Seconds at the start of each phase that are excluded from the average (OS write-cache burst).
pub const DEFAULT_WARMUP_SECS: f64 = 5.0;

/// Minimum measured time after the warm-up before a speed/ETA is shown.
pub const MIN_MEASURE_SECS: f64 = 2.0;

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
    last_bytes: u64,
    bytes_total: u64,
    /// `(secs, bytes_done)` of the first sample after the warm-up: the start of the average.
    baseline: Option<(f64, u64)>,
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
            last_bytes: 0,
            bytes_total: 0,
            baseline: None,
        }
    }

    pub fn reset(&mut self) {
        self.phase_start_secs = None;
        self.last_bytes = 0;
        self.bytes_total = 0;
        self.baseline = None;
    }

    /// Feeds a new `(elapsed_secs, TransferProgress)` observation and returns the average speed
    /// since the start of the phase (after the warm-up) plus the resulting ETA.
    pub fn update(
        &mut self,
        now_secs: f64,
        progress: TransferProgress,
    ) -> Option<TransferEstimate> {
        if progress.bytes_total == 0 {
            self.reset();
            return None;
        }

        // A new transfer phase starts when the total changes or the byte counter goes backwards
        let phase_changed =
            self.bytes_total != progress.bytes_total || progress.bytes_done < self.last_bytes;
        if phase_changed || self.phase_start_secs.is_none() {
            self.phase_start_secs = Some(now_secs);
            self.last_bytes = progress.bytes_done;
            self.bytes_total = progress.bytes_total;
            self.baseline = None;
            return None;
        }
        self.last_bytes = progress.bytes_done;

        let start = self.phase_start_secs.unwrap_or(now_secs);
        if now_secs - start < self.warmup_secs {
            return None;
        }
        let (base_t, base_bytes) = *self.baseline.get_or_insert((now_secs, progress.bytes_done));

        let measured_secs = now_secs - base_t;
        let measured_bytes = progress.bytes_done.saturating_sub(base_bytes);
        if measured_secs < MIN_MEASURE_SECS || measured_bytes == 0 {
            return None;
        }

        let bps = measured_bytes as f64 / measured_secs;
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

/// Formats the average speed, e.g. `"18.4 MB/s"`.
pub fn format_transfer_speed(est: &TransferEstimate) -> String {
    format!("{:.1} MB/s", est.mb_per_sec())
}

/// Formats the remaining time, e.g. `"4m 15s remaining"`.
pub fn format_transfer_remaining(est: &TransferEstimate) -> String {
    format!("{} remaining", format_duration_compact(est.eta_secs))
}

/// Formats a transfer estimate on one line, e.g. `"18.4 MB/s · 4m 15s remaining"`.
pub fn format_transfer_estimate(est: &TransferEstimate) -> String {
    format!(
        "{} · {}",
        format_transfer_speed(est),
        format_transfer_remaining(est)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1024 * 1024;

    fn tp(bytes_done: u64, bytes_total: u64) -> TransferProgress {
        TransferProgress {
            bytes_done,
            bytes_total,
        }
    }

    #[test]
    fn suppresses_estimate_until_warmup_and_measurement_window_passed() {
        let mut est = TransferRateEstimator::default();
        let total = 1000 * MIB;
        let mut shown_at = None;
        for sec in 0..=10u64 {
            let out = est.update(sec as f64, tp(sec * 20 * MIB, total));
            if out.is_some() && shown_at.is_none() {
                shown_at = Some(sec);
            }
        }
        // Warm-up ends at 5 s (baseline), 2 s of measurement → first estimate at 7 s
        assert_eq!(shown_at, Some(7));

        let out = est.update(11.0, tp(11 * 20 * MIB, total)).unwrap();
        assert!(
            (out.mb_per_sec() - 20.0).abs() < 0.01,
            "got {}",
            out.mb_per_sec()
        );
        // 780 MiB left at 20 MiB/s
        assert_eq!(out.eta_secs, 39);
    }

    #[test]
    fn excludes_initial_cache_burst_from_average() {
        let mut est = TransferRateEstimator::default();
        let total = 2000 * MIB;

        // 1 s burst at 200 MB/s into the write cache, then a steady 20 MB/s
        est.update(0.0, tp(0, total));
        let mut done = 200 * MIB;
        est.update(1.0, tp(done, total));
        let mut last = None;
        for sec in 2..=30 {
            done += 20 * MIB;
            last = est.update(sec as f64, tp(done, total));
        }
        let settled = last.expect("estimate expected");
        assert!(
            (settled.mb_per_sec() - 20.0).abs() < 0.01,
            "burst must not inflate the average: {:.2} MB/s",
            settled.mb_per_sec()
        );
    }

    #[test]
    fn average_stays_calm_when_individual_ticks_jitter() {
        let mut est = TransferRateEstimator::default();
        let total = 4000 * MIB;
        let mut done = 0;
        let mut speeds = Vec::new();
        // Alternating 5 / 35 MB/s ticks (avg 20) — an instantaneous display would swing wildly
        for sec in 0..=120u64 {
            if sec > 0 {
                done += if sec % 2 == 0 { 35 * MIB } else { 5 * MIB };
            }
            if let Some(out) = est.update(sec as f64, tp(done, total)) {
                if sec >= 30 {
                    speeds.push(out.mb_per_sec());
                }
            }
        }
        let min = speeds.iter().cloned().fold(f64::MAX, f64::min);
        let max = speeds.iter().cloned().fold(f64::MIN, f64::max);
        assert!(
            max - min < 1.5,
            "average should be steady: {min:.2}..{max:.2}"
        );
    }

    #[test]
    fn resets_on_new_phase() {
        let mut est = TransferRateEstimator::default();
        for sec in 0..=10u64 {
            est.update(sec as f64, tp(sec * 20 * MIB, 2000 * MIB));
        }
        assert!(est.update(10.5, tp(210 * MIB, 2000 * MIB)).is_some());
        // New phase with a different total restarts warm-up and measurement
        assert!(est.update(11.0, tp(10 * MIB, 500 * MIB)).is_none());
        assert!(est.update(17.0, tp(100 * MIB, 500 * MIB)).is_none());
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
            "18.4 MB/s · 4m 15s remaining"
        );
        assert_eq!(format_transfer_speed(&est), "18.4 MB/s");
        assert_eq!(format_transfer_remaining(&est), "4m 15s remaining");
    }
}
