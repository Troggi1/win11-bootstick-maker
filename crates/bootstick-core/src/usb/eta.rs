use crate::usb::MIB;

pub const DEFAULT_WARMUP_SECS: f64 = 5.0;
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
        self.bytes_per_sec / MIB as f64
    }
}

#[derive(Debug, Clone)]
pub struct TransferRateEstimator {
    warmup_secs: f64,
    phase_start_secs: Option<f64>,
    last_bytes: u64,
    bytes_total: u64,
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
        *self = Self::new(self.warmup_secs);
    }

    pub fn update(&mut self, now: f64, p: TransferProgress) -> Option<TransferEstimate> {
        if !now.is_finite() || p.bytes_total == 0 {
            self.reset();
            return None;
        }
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

pub fn format_duration_compact(s: u64) -> String {
    if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        format!("{}m {:02}s", s / 60, s % 60)
    } else {
        format!("{}h {:02}m", s / 3600, (s % 3600) / 60)
    }
}
pub fn format_transfer_speed(e: &TransferEstimate) -> String {
    format!("{:.1} MB/s", e.mb_per_sec())
}
pub fn format_transfer_remaining(e: &TransferEstimate) -> String {
    format!("{} remaining", format_duration_compact(e.eta_secs))
}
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

    #[test]
    fn warmup_burst_exclusion_jitter_phase_reset_and_formatting_work() {
        let tp = |d, t| TransferProgress {
            bytes_done: d,
            bytes_total: t,
        };
        let mut est = TransferRateEstimator::default();
        assert!(est.update(f64::NAN, tp(10 * MIB, 100 * MIB)).is_none());
        assert_eq!(
            (0..=10u64).find(|&s| est.update(s as f64, tp(s * 20 * MIB, 1000 * MIB)).is_some()),
            Some(7)
        );
        let out = est.update(11.0, tp(220 * MIB, 1000 * MIB)).unwrap();
        assert!((out.mb_per_sec() - 20.0).abs() < 0.01 && out.eta_secs == 39);
        assert!(
            est.update(12.0, tp(10 * MIB, 500 * MIB)).is_none()
                && est.update(17.0, tp(100 * MIB, 500 * MIB)).is_none()
        );

        let (mut est2, mut done, mut last) = (TransferRateEstimator::default(), 200 * MIB, None);
        est2.update(0.0, tp(0, 2000 * MIB));
        est2.update(1.0, tp(done, 2000 * MIB));
        for s in 2..=30 {
            done += 20 * MIB;
            last = est2.update(s as f64, tp(done, 2000 * MIB));
        }
        assert!((last.unwrap().mb_per_sec() - 20.0).abs() < 0.01);

        let (mut est3, mut d3, mut min, mut max) =
            (TransferRateEstimator::default(), 0u64, f64::MAX, f64::MIN);
        for s in 0..=120u64 {
            if s > 0 {
                d3 += if s % 2 == 0 { 35 * MIB } else { 5 * MIB };
            }
            if let Some(o) = est3.update(s as f64, tp(d3, 4000 * MIB)) {
                if s >= 30 {
                    min = min.min(o.mb_per_sec());
                    max = max.max(o.mb_per_sec());
                }
            }
        }
        assert!(max - min < 1.5);
        assert_eq!(
            (
                format_duration_compact(42),
                format_duration_compact(195),
                format_duration_compact(3900)
            ),
            ("42s".into(), "3m 15s".into(), "1h 05m".into())
        );
        assert_eq!(
            format_transfer_estimate(&TransferEstimate {
                bytes_per_sec: 18.4 * MIB as f64,
                eta_secs: 255
            }),
            "18.4 MB/s · 4m 15s remaining"
        );
    }
}
