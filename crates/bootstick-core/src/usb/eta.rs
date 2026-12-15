//! Average transfer rate (MB/s) and remaining-time (ETA) estimator for USB copy and verify phases.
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

use crate::usb::MIB;

/// Seconds at the start of each phase that are excluded from the average (OS write-cache burst).
pub const DEFAULT_WARMUP_SECS: f64 = 5.0;

/// Minimum measured time after the warm-up before a speed/ETA is shown.
pub const MIN_MEASURE_SECS: f64 = 2.0;

/// Byte-level transfer snapshot fed to [`TransferRateEstimator::update`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransferProgress {
    pub bytes_done: u64,
    pub bytes_total: u64,
}

/// Estimated sustained transfer throughput and remaining duration.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransferEstimate {
    pub bytes_per_sec: f64,
    pub eta_secs: u64,
}

impl TransferEstimate {
    /// Returns the estimated throughput in MiB/s.
    pub fn mb_per_sec(&self) -> f64 {
        self.bytes_per_sec / MIB as f64
    }
}

/// Stateful per-phase transfer speed and ETA estimator that discards initial OS cache bursts.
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
    /// Creates an estimator with a custom warm-up duration in seconds.
    pub fn new(warmup_secs: f64) -> Self {
        Self {
            warmup_secs,
            phase_start_secs: None,
            last_bytes: 0,
            bytes_total: 0,
            baseline: None,
        }
    }

    /// Clears all recorded samples while retaining the configured warm-up duration.
    pub fn reset(&mut self) {
        *self = Self::new(self.warmup_secs);
    }

    /// Feeds a new `(now, TransferProgress)` observation and returns the average speed since
    /// the start of the phase (after warm-up) plus the resulting ETA. Resets and returns `None`
    /// on non-finite timestamps or when `bytes_total == 0`.
    pub fn update(&mut self, now: f64, p: TransferProgress) -> Option<TransferEstimate> {
        if !now.is_finite() || p.bytes_total == 0 {
            self.reset();
            return None;
        }
        // A new transfer phase starts when the total changes or the byte counter goes backwards.
        if self.bytes_total != p.bytes_total
            || p.bytes_done < self.last_bytes
            || self.phase_start_secs.is_none()
        {
            (
                self.phase_start_secs,
                self.last_bytes,
                self.bytes_total,
                self.baseline,
            ) = (Some(now), p.bytes_done, p.bytes_total, None);
            return None;
        }
        self.last_bytes = p.bytes_done;
        if now - self.phase_start_secs.unwrap_or(now) < self.warmup_secs {
            return None;
        }
        let (bt, bb) = *self.baseline.get_or_insert((now, p.bytes_done));
        let (dt, db) = (now - bt, p.bytes_done.saturating_sub(bb));
        if dt < MIN_MEASURE_SECS || db == 0 {
            return None;
        }
        let bps = db as f64 / dt;
        Some(TransferEstimate {
            bytes_per_sec: bps,
            eta_secs: (p.bytes_total.saturating_sub(p.bytes_done) as f64 / bps).ceil() as u64,
        })
    }
}

/// Formats a duration in seconds compactly, e.g. `"42s"`, `"3m 15s"`, or `"1h 05m"`.
pub fn format_duration_compact(s: u64) -> String {
    if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        format!("{}m {:02}s", s / 60, s % 60)
    } else {
        format!("{}h {:02}m", s / 3600, (s % 3600) / 60)
    }
}

/// Formats the average speed, e.g. `"18.4 MB/s"`.
pub fn format_transfer_speed(e: &TransferEstimate) -> String {
    format!("{:.1} MB/s", e.mb_per_sec())
}

/// Formats the remaining time, e.g. `"4m 15s remaining"`.
pub fn format_transfer_remaining(e: &TransferEstimate) -> String {
    format!("{} remaining", format_duration_compact(e.eta_secs))
}

/// Formats a transfer estimate on one line, e.g. `"18.4 MB/s · 4m 15s remaining"`.
pub fn format_transfer_estimate(e: &TransferEstimate) -> String {
    format!(
        "{} · {}",
        format_transfer_speed(e),
        format_transfer_remaining(e)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tp(bytes_done: u64, bytes_total: u64) -> TransferProgress {
        TransferProgress {
            bytes_done,
            bytes_total,
        }
    }

    #[test]
    fn suppresses_estimate_until_warmup_and_measurement_window_passed() {
        let mut est = TransferRateEstimator::default();
        // Warm-up ends at 5 s (baseline), 2 s of measurement -> first estimate at 7 s.
        let shown_at =
            (0..=10u64).find(|&s| est.update(s as f64, tp(s * 20 * MIB, 1000 * MIB)).is_some());
        assert_eq!(shown_at, Some(7));

        let out = est.update(11.0, tp(220 * MIB, 1000 * MIB)).unwrap();
        assert!(
            (out.mb_per_sec() - 20.0).abs() < 0.01,
            "got {}",
            out.mb_per_sec()
        );
        // 780 MiB left at 20 MiB/s.
        assert_eq!(out.eta_secs, 39);
    }

    #[test]
    fn resets_on_non_finite_timestamp() {
        let mut est = TransferRateEstimator::default();
        assert!(est.update(f64::NAN, tp(10 * MIB, 100 * MIB)).is_none());
    }

    #[test]
    fn excludes_initial_cache_burst_from_average() {
        let mut est = TransferRateEstimator::default();
        let total = 2000 * MIB;

        // 1 s burst at 200 MB/s into the write cache, then a steady 20 MB/s.
        est.update(0.0, tp(0, total));
        let mut done = 200 * MIB;
        est.update(1.0, tp(done, total));
        let mut last = None;
        for s in 2..=30 {
            done += 20 * MIB;
            last = est.update(s as f64, tp(done, total));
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
        let (mut done, mut min, mut max) = (0u64, f64::MAX, f64::MIN);
        // Alternating 5 / 35 MB/s ticks (avg 20) — an instantaneous display would swing wildly.
        for s in 0..=120u64 {
            if s > 0 {
                done += if s % 2 == 0 { 35 * MIB } else { 5 * MIB };
            }
            if let Some(o) = est.update(s as f64, tp(done, total)) {
                if s >= 30 {
                    min = min.min(o.mb_per_sec());
                    max = max.max(o.mb_per_sec());
                }
            }
        }
        assert!(
            max - min < 1.5,
            "average should be steady: {min:.2}..{max:.2}"
        );
    }

    #[test]
    fn resets_on_new_phase() {
        let mut est = TransferRateEstimator::default();
        for s in 0..=10u64 {
            est.update(s as f64, tp(s * 20 * MIB, 1000 * MIB));
        }
        assert!(est.update(11.0, tp(220 * MIB, 1000 * MIB)).is_some());
        // New phase with a different total restarts warm-up and measurement.
        assert!(est.update(12.0, tp(10 * MIB, 500 * MIB)).is_none());
        assert!(est.update(17.0, tp(100 * MIB, 500 * MIB)).is_none());
    }

    #[test]
    fn formats_durations_and_estimates_cleanly() {
        assert_eq!(format_duration_compact(42), "42s");
        assert_eq!(format_duration_compact(195), "3m 15s");
        assert_eq!(format_duration_compact(3900), "1h 05m");

        let est = TransferEstimate {
            bytes_per_sec: 18.4 * MIB as f64,
            eta_secs: 255,
        };
        assert_eq!(format_transfer_speed(&est), "18.4 MB/s");
        assert_eq!(format_transfer_remaining(&est), "4m 15s remaining");
        assert_eq!(
            format_transfer_estimate(&est),
            "18.4 MB/s · 4m 15s remaining"
        );
    }
}
