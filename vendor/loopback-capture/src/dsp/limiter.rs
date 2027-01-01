use super::pole_seconds;

const LOOKAHEAD_SECONDS: f64 = 0.005;
/// Covers half a cycle of 33 Hz, so the gain cannot ripple along with a bassline.
const HOLD_SECONDS: f64 = 0.015;
const RELEASE_SECONDS: f64 = 0.15;
/// -1 dBFS leaves room for peaks between samples in the DAC.
const CEILING: f64 = 0.89;

/// Look-ahead peak limiter. The required gain is held over a sliding window,
/// released slowly, and then averaged over the look-ahead. The average is never
/// above what the delayed sample needs, so the ceiling holds without any
/// clipping, and the gain curve has no corners that would add distortion.
pub struct Limiter {
    delay: Box<[[f32; 2]]>,
    delay_index: usize,
    released: f64,
    release: f64,
    /// Monotonic queue of `(position, peak)` over the last `peaks.len()` samples.
    peaks: Box<[(u64, f32)]>,
    head: usize,
    count: usize,
    position: u64,
    history: Box<[f64]>,
    history_index: usize,
    history_sum: f64,
}

impl Limiter {
    pub fn new(sample_rate: f64) -> Self {
        let lookahead = ((LOOKAHEAD_SECONDS * sample_rate).round() as usize).max(1);
        let hold = lookahead + 1 + (HOLD_SECONDS * sample_rate).round() as usize;
        Self {
            delay: vec![[0.0; 2]; lookahead].into(),
            delay_index: 0,
            released: 1.0,
            release: pole_seconds(RELEASE_SECONDS, sample_rate),
            peaks: vec![(0, 0.0); hold].into(),
            head: 0,
            count: 0,
            position: 0,
            history: vec![1.0; lookahead + 1].into(),
            history_index: 0,
            history_sum: (lookahead + 1) as f64,
        }
    }

    pub fn latency(&self) -> usize {
        self.delay.len()
    }

    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            let peak = f64::from(self.sliding_peak(l.abs().max(r.abs())));
            let required = if peak > CEILING { CEILING / peak } else { 1.0 };
            self.released = (self.released + (1.0 - self.released) * self.release).min(required);
            // Snap to unity so an idle limiter is bit-transparent.
            if self.released > 1.0 - 1e-7 {
                self.released = 1.0;
            }

            self.history_sum += self.released - self.history[self.history_index];
            self.history[self.history_index] = self.released;
            self.history_index += 1;
            if self.history_index >= self.history.len() {
                self.history_index = 0;
                // Recompute once per cycle so rounding can never accumulate.
                self.history_sum = self.history.iter().sum();
            }
            let gain = (self.history_sum / self.history.len() as f64).min(1.0);

            let delayed = std::mem::replace(&mut self.delay[self.delay_index], [*l, *r]);
            self.delay_index += 1;
            if self.delay_index >= self.delay.len() {
                self.delay_index = 0;
            }
            *l = (f64::from(delayed[0]) * gain) as f32;
            *r = (f64::from(delayed[1]) * gain) as f32;
        }
    }

    fn sliding_peak(&mut self, magnitude: f32) -> f32 {
        let size = self.peaks.len();
        let wrap = |index: usize| if index >= size { index - size } else { index };
        if self.count > 0 && self.peaks[self.head].0 + size as u64 <= self.position {
            self.head = wrap(self.head + 1);
            self.count -= 1;
        }
        while self.count > 0 && self.peaks[wrap(self.head + self.count - 1)].1 <= magnitude {
            self.count -= 1;
        }
        self.peaks[wrap(self.head + self.count)] = (self.position, magnitude);
        self.count += 1;
        self.position += 1;
        self.peaks[self.head].1
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;

    #[test]
    fn is_bit_transparent_below_the_ceiling() {
        let mut limiter = Limiter::new(SR as f64);
        let input = sine(997.0, 0.8, SR);
        let (mut left, mut right) = (input.clone(), input.clone());
        limiter.process(&mut left, &mut right);
        let delay = limiter.latency();
        assert_eq!(left[delay..], input[..SR - delay]);
    }

    #[test]
    fn holds_the_ceiling_without_distorting_what_plays_over_loud_bass() {
        let mut limiter = Limiter::new(SR as f64);
        let mut left: Vec<f32> = sine(50.0, 1.2, SR * 2)
            .iter()
            .zip(sine(3_000.0, 0.1, SR * 2))
            .map(|(bass, tone)| bass + tone)
            .collect();
        let mut right = left.clone();
        limiter.process(&mut left, &mut right);
        assert!(left.iter().all(|s| f64::from(s.abs()) <= CEILING + 1e-6));
        // Gain ripple at the bass rate would show as sidebands 100 Hz off.
        let steady = &left[SR..];
        let sideband = db(level(steady, 3_100.0) / level(steady, 3_000.0));
        assert!(sideband < -90.0, "{sideband}");
    }
}
