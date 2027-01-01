use super::biquad::{Biquad, Coefficients};
use std::f64::consts::{FRAC_1_SQRT_2, LN_2};

/// Low enough to keep voices out of the shaper, where they would intermodulate.
const CROSSOVER_HZ: f64 = 100.0;
const DRIVE_RANGE: f64 = 4.0;
const MAKEUP_RANGE: f64 = 0.5;
const SMALL_DELTA: f64 = 1e-5;

/// Drives only the low band, like an amp working hard on the subs. The stage
/// adds the difference between the driven and the clean low band to the
/// untouched input. Recombining split bands and blending that with the dry
/// signal would cancel around the crossover, right where a kick has its punch.
pub struct Saturation {
    drive: f64,
    gain: f64,
    wet: f64,
    low: [Biquad; 2],
    shaper: [Shaper; 2],
}

impl Saturation {
    pub fn new(sample_rate: f64) -> Self {
        let low = Coefficients::low_pass(sample_rate, CROSSOVER_HZ, FRAC_1_SQRT_2);
        Self {
            drive: 1.0,
            gain: 1.0,
            wet: 0.0,
            low: [Biquad::new(low); 2],
            shaper: [Shaper::default(); 2],
        }
    }

    pub fn set_amount(&mut self, amount: f64) {
        self.wet = amount.clamp(0.0, 1.0);
        self.drive = 1.0 + self.wet * DRIVE_RANGE;
        self.gain = (1.0 + self.wet * MAKEUP_RANGE) / self.drive;
    }

    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let (drive, gain, wet) = (self.drive, self.gain, self.wet);
        for (channel, samples) in [left, right].into_iter().enumerate() {
            let filter = &mut self.low[channel];
            let shaper = &mut self.shaper[channel];
            for sample in samples {
                let input = f64::from(*sample);
                let low = filter.process(input);
                *sample = (input + (shaper.process(low * drive) * gain - low) * wet) as f32;
            }
        }
    }
}

/// tanh with first-order antiderivative anti-aliasing.
#[derive(Clone, Copy, Default)]
struct Shaper {
    previous: f64,
    previous_log_cosh: f64,
}

impl Shaper {
    fn process(&mut self, value: f64) -> f64 {
        let current = log_cosh(value);
        let delta = value - self.previous;
        let output = if delta.abs() < SMALL_DELTA {
            ((value + self.previous) * 0.5).tanh()
        } else {
            (current - self.previous_log_cosh) / delta
        };
        self.previous = value;
        self.previous_log_cosh = current;
        output
    }
}

fn log_cosh(value: f64) -> f64 {
    let magnitude = value.abs();
    magnitude + (-2.0 * magnitude).exp().ln_1p() - LN_2
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;

    fn gain_db(amount: f64, hz: f64, amplitude: f64) -> f64 {
        let mut saturation = Saturation::new(SR as f64);
        saturation.set_amount(amount);
        let input = sine(hz, amplitude, SR);
        let (mut left, mut right) = (input.clone(), input.clone());
        saturation.process(&mut left, &mut right);
        db(rms(&left[SR / 2..]) / rms(&input[SR / 2..]))
    }

    #[test]
    fn leaves_the_high_band_untouched_and_squeezes_loud_bass() {
        assert!(gain_db(1.0, 5_000.0, 0.4).abs() < 0.1);
        let squeezed = gain_db(1.0, 50.0, 0.6);
        assert!((-14.0..-1.0).contains(&squeezed), "{squeezed}");
    }

    #[test]
    fn does_not_notch_out_the_punch_of_a_kick() {
        for amount in [0.28, 0.5, 1.0] {
            for hz in [90.0, 130.0, 180.0, 250.0] {
                assert!(gain_db(amount, hz, 0.02) > -1.0, "{amount} {hz}");
            }
        }
    }
}
