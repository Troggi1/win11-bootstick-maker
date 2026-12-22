//! Average transfer rate (MB/s) of the current step and remaining time for the whole stick.
//!
//! The displayed speed is the plain average from the start of the phase up to now
//! (`bytes moved / time elapsed`). Unlike an instantaneous or short-window rate this barely moves
//! once a few seconds have passed, so the number reads calm instead of jumping with every tick.
//!
//! [`RemainingTime`] works on the overall progress, which is proportional to time (see
//! [`crate::usb::timeline`]), and therefore covers every step that is still to come.
//!
//! Windows may buffer the very first USB writes in RAM, which would make the first seconds look
//! far faster than the stick really is. The first [`DEFAULT_WARMUP_SECS`] of each phase are
//! therefore left out of the average: the measurement starts at the first sample after the
//! warm-up and nothing is shown until [`MIN_MEASURE_SECS`] of real data has been collected.

use crate::usb::timeline::PREPARATION_SHARE;
use crate::usb::MIB;
use std::collections::VecDeque;

/// Seconds at the start of each phase that are excluded from the average (OS write-cache burst).
pub const DEFAULT_WARMUP_SECS: f64 = 5.0;

/// Minimum measured time after the warm-up before a speed is shown.
pub const MIN_MEASURE_SECS: f64 = 2.0;

/// Byte-level transfer snapshot fed to [`TransferRateEstimator::update`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransferProgress {
    pub bytes_done: u64,
    pub bytes_total: u64,
}

/// Estimated sustained transfer throughput.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransferEstimate {
    pub bytes_per_sec: f64,
}

impl TransferEstimate {
    /// Returns the estimated throughput in MiB/s.
    pub fn mb_per_sec(&self) -> f64 {
        self.bytes_per_sec / MIB as f64
    }
}

/// Stateful per-phase transfer speed estimator that discards initial OS cache bursts.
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
    /// the start of the phase (after warm-up). Resets and returns `None`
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
        Some(TransferEstimate {
            bytes_per_sec: db as f64 / dt,
        })
    }
}

/// Seconds of recent progress used to predict the remaining time.
const WINDOW_SECS: f64 = 60.0;
/// Recent progress needed before a time is shown.
const MIN_WINDOW_SECS: f64 = 8.0;

/// Predicts when the whole build ends from its recent overall progress. Between two updates the
/// time simply counts down, and small corrections are ignored so the display stays calm.
#[derive(Debug, Clone, Default)]
pub struct RemainingTime {
    /// `(secs, overall progress)`, at most one sample per second.
    samples: VecDeque<(f64, f64)>,
    first_secs: Option<f64>,
    finish_at: Option<f64>,
}

impl RemainingTime {
    /// Feeds the overall progress (`0.0..=1.0`) at `now` seconds since the build started.
    pub fn update(&mut self, now: f64, progress: f32) {
        // The preparation says nothing about how fast the stick is.
        if progress < PREPARATION_SHARE {
            return;
        }
        // Skip the write-cache burst at the beginning, like the speed display does.
        if now - *self.first_secs.get_or_insert(now) < DEFAULT_WARMUP_SECS
            || self.samples.back().is_some_and(|(t, _)| now - t < 1.0)
        {
            return;
        }
        self.samples.push_back((now, f64::from(progress)));
        while self.samples.len() > 2 && now - self.samples[1].0 >= WINDOW_SECS {
            self.samples.pop_front();
        }
        let (t0, p0) = self.samples[0];
        let (dt, dp) = (now - t0, f64::from(progress) - p0);
        if dt < MIN_WINDOW_SECS || dp <= 0.0 {
            return;
        }
        let left = (1.0 - f64::from(progress)) * dt / dp;
        let keep = self
            .finish_at
            .is_some_and(|f| (f - now - left).abs() <= (left * 0.08).max(10.0));
        if !keep {
            self.finish_at = Some(now + left);
        }
    }

    /// Seconds left at `now`, or `None` while there is not enough data yet.
    pub fn secs_left(&self, now: f64) -> Option<f64> {
        self.finish_at.map(|f| (f - now).max(0.0))
    }

    /// Text for the UI, e.g. `"About 5 min left"`.
    pub fn label(&self, now: f64) -> String {
        match self.secs_left(now) {
            None => "Calculating time left...".into(),
            Some(s) if s < 5.0 => "Almost done".into(),
            Some(s) if s < 45.0 => "Less than a minute left".into(),
            Some(s) => match (s / 60.0).round().max(1.0) as u64 {
                m if m < 60 => format!("About {m} min left"),
                m => format!("About {} h {} min left", m / 60, m % 60),
            },
        }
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
        };
        assert_eq!(format_transfer_speed(&est), "18.4 MB/s");
    }

    #[test]
    fn remaining_time_counts_down_calmly_and_reads_naturally() {
        let mut left = RemainingTime::default();
        assert_eq!(left.label(0.0), "Calculating time left...");
        // 0.2 % per second with uneven ticks: 500 s in total.
        for s in 0..=100 {
            let jitter = if s % 2 == 0 { 0.0008 } else { 0.0 };
            left.update(f64::from(s), 0.02 + s as f32 * 0.002 + jitter);
        }
        let at_100 = left.secs_left(100.0).unwrap();
        assert!((at_100 - 390.0).abs() < 45.0, "{at_100}");
        // Without news the time keeps counting down.
        assert!((left.secs_left(110.0).unwrap() - (at_100 - 10.0)).abs() < 0.01);

        for (secs, text) in [
            (2.0, "Almost done"),
            (30.0, "Less than a minute left"),
            (70.0, "About 1 min left"),
            (290.0, "About 5 min left"),
            (4800.0, "About 1 h 20 min left"),
        ] {
            left.finish_at = Some(secs);
            assert_eq!(left.label(0.0), text);
        }
    }
}
