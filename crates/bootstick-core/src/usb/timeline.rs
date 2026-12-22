//! Turns the build steps' own progress values into an overall progress that is proportional to
//! time, so the percentage and the remaining time cover the whole stick and not just one step.

/// Work of each step in bytes, before weighting (see [`Timeline::new`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BuildWork {
    /// ISO files that are copied one by one, without a separately split `install.wim`.
    pub iso_files: u64,
    /// Bytes DISM splits, and whether it writes them straight to the (slow) stick.
    pub split: u64,
    pub split_on_stick: bool,
    /// Split parts copied to the stick afterwards.
    pub split_parts: u64,
    /// Agent and custom installers.
    pub payload: u64,
    pub drivers: u64,
    /// Bytes read back at the end (0 when the check is off).
    pub verify: u64,
}

/// End of each step on the scale used inside the builder. The first entry ends the preparation.
const STEP_ENDS: [f32; 8] = [0.20, 0.55, 0.60, 0.77, 0.86, 0.94, 0.96, 1.0];

/// Share of the overall progress reserved for the preparation (checks, erasing the stick).
pub const PREPARATION_SHARE: f32 = 0.02;

/// Piecewise linear map from builder progress to overall progress.
#[derive(Debug, Clone, Copy)]
pub struct Timeline {
    ends: [f32; 8],
}

impl Timeline {
    /// Weights are relative to writing one large file to the stick. Measured on a real USB 3
    /// stick: many small files and drivers take about twice as long per byte, splitting on the
    /// internal drive takes about 6 % of the time the copy takes, and reading back is faster.
    pub fn new(w: &BuildWork) -> Self {
        let b = |bytes: u64, weight: f64| bytes as f64 * weight;
        let mut steps = [
            b(w.iso_files, 2.0),
            b(w.split, if w.split_on_stick { 1.0 } else { 0.06 }),
            b(w.split_parts, 1.0),
            b(w.payload, 1.0),
            b(w.drivers, 2.0),
            0.0,
            b(w.verify, 0.4),
        ];
        // Writing the guide and flushing the stick.
        steps[5] = (steps.iter().sum::<f64>() * 0.01).max(1.0);
        let total: f64 = steps.iter().sum();
        let (mut ends, mut done) = ([PREPARATION_SHARE; 8], 0.0);
        for (end, step) in ends[1..].iter_mut().zip(steps) {
            done += step;
            *end = PREPARATION_SHARE + (1.0 - PREPARATION_SHARE) * (done / total) as f32;
        }
        ends[7] = 1.0;
        Self { ends }
    }

    /// Leaves the builder's progress unchanged (test runs without a stick).
    pub fn unchanged() -> Self {
        Self { ends: STEP_ENDS }
    }

    /// Overall progress (`0.0..=1.0`) for the builder progress `f`.
    pub fn overall(&self, f: f32) -> f32 {
        let f = f.clamp(0.0, 1.0);
        let i = STEP_ENDS.iter().position(|&e| f <= e).unwrap_or(7);
        let (a0, b0) = match i {
            0 => (0.0, 0.0),
            _ => (STEP_ENDS[i - 1], self.ends[i - 1]),
        };
        if f >= STEP_ENDS[i] {
            return self.ends[i];
        }
        (b0 + (self.ends[i] - b0) * (f - a0) / (STEP_ENDS[i] - a0)).min(self.ends[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usb::MIB;

    /// Sizes of a real stick (German Windows 11 ISO, NVIDIA driver).
    fn real_stick() -> BuildWork {
        BuildWork {
            iso_files: 860 * MIB,
            split: 7721 * MIB,
            split_parts: 7721 * MIB,
            payload: 27 * MIB,
            drivers: 1300 * MIB,
            ..Default::default()
        }
    }

    #[test]
    fn overall_progress_never_goes_back_and_ends_at_one() {
        for w in [BuildWork::default(), real_stick()] {
            let (t, mut last) = (Timeline::new(&w), 0.0);
            for i in 0..=1000 {
                let f = t.overall(i as f32 / 1000.0);
                assert!(f >= last, "{last} -> {f}");
                last = f;
            }
            assert_eq!(last, 1.0);
        }
    }

    #[test]
    fn large_windows_image_gets_most_of_the_progress() {
        let t = Timeline::new(&real_stick());
        // The builder reports 60 % when the large image has not even started.
        assert!(t.overall(0.60) < 0.25, "{}", t.overall(0.60));
        assert!(t.overall(0.77) > 0.70, "{}", t.overall(0.77));
    }

    #[test]
    fn unchanged_keeps_the_builder_progress() {
        for f in [0.0, 0.1, 0.5, 0.78, 0.95, 1.0] {
            assert!((Timeline::unchanged().overall(f) - f).abs() < 1e-5);
        }
    }

    /// Replays the timings measured on a real stick second by second.
    #[test]
    fn remaining_time_covers_the_whole_stick() {
        use crate::usb::eta::RemainingTime;
        let (t, mut left) = (Timeline::new(&real_stick()), RemainingTime::default());
        // (seconds, builder progress from, to, reports progress while running)
        let steps = [
            (14, 0.0, 0.20, false),
            (44, 0.20, 0.55, true),
            (11, 0.55, 0.60, false),
            (191, 0.60, 0.77, true),
            (5, 0.77, 0.86, false),
            (72, 0.86, 0.94, true),
        ];
        let total: i32 = steps.iter().map(|s| s.0).sum();
        let mut now = 0;
        for (secs, from, to, live) in steps {
            for s in 0..secs {
                if live || s == 0 {
                    let f = from + (to - from) * s as f32 / secs as f32;
                    left.update(now as f64, t.overall(f));
                }
                if let Some(est) = left.secs_left(now as f64) {
                    let real = (total - now) as f64;
                    assert!(
                        (est - real).abs() <= 25.0 + real * 0.25,
                        "after {now} s: estimated {est:.0} s, really {real:.0} s"
                    );
                } else {
                    assert!(now < 40, "no estimate after {now} s");
                }
                now += 1;
            }
        }
    }
}
