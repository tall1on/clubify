use super::biquad::{Biquad, Coefficients};
use std::f64::consts::FRAC_1_SQRT_2;

const BAND_LOW_HZ: f64 = 66.0;
const BAND_HIGH_HZ: f64 = 115.0;
const OUTPUT_HZ: f64 = 62.0;
const OUTPUT_GAIN: f64 = 1.5;
const ENVELOPE_SECONDS: f64 = 0.05;
/// Share of the envelope a cycle must reach before it may toggle the octave.
const HYSTERESIS: f64 = 0.25;
const SILENCE: f64 = 1e-5;

/// Octave-down synthesizer in the style of the dbx 120 that hip-hop clubs rack
/// up in front of their subs. Kicks and bass notes between 66 and 115 Hz get a
/// matching tone one octave lower. The polarity only flips at a zero crossing,
/// so the divider itself cannot click.
pub struct SubHarmonics {
    gain: f64,
    band: [Biquad; 2],
    output: [Biquad; 2],
    envelope_decay: f64,
    envelope: f64,
    polarity: f64,
    armed: bool,
}

impl SubHarmonics {
    pub fn new(sample_rate: f64) -> Self {
        let output = Coefficients::low_pass(sample_rate, OUTPUT_HZ, FRAC_1_SQRT_2);
        Self {
            gain: 0.0,
            band: [
                Biquad::new(Coefficients::high_pass(sample_rate, BAND_LOW_HZ)),
                Biquad::new(Coefficients::low_pass(
                    sample_rate,
                    BAND_HIGH_HZ,
                    FRAC_1_SQRT_2,
                )),
            ],
            output: [Biquad::new(output); 2],
            envelope_decay: (-1.0 / (ENVELOPE_SECONDS * sample_rate)).exp(),
            envelope: 0.0,
            polarity: 1.0,
            armed: false,
        }
    }

    pub fn set_amount(&mut self, amount: f64) {
        self.gain = amount.clamp(0.0, 1.0) * OUTPUT_GAIN;
    }

    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            let mono = (f64::from(*l) + f64::from(*r)) * 0.5;
            let low = self.band[0].process(mono);
            let band = self.band[1].process(low);
            self.envelope = band.abs().max(self.envelope * self.envelope_decay);
            if band < -self.envelope * HYSTERESIS && self.envelope > SILENCE {
                self.armed = true;
            } else if self.armed && band >= 0.0 {
                self.armed = false;
                self.polarity = -self.polarity;
            }
            let first = self.output[0].process(band * self.polarity);
            let sub = self.output[1].process(first) * self.gain;
            *l = (f64::from(*l) + sub) as f32;
            *r = (f64::from(*r) + sub) as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;

    #[test]
    fn adds_an_octave_below_a_kick_and_leaves_vocals_alone() {
        let run = |hz: f64| {
            let mut sub = SubHarmonics::new(SR as f64);
            sub.set_amount(1.0);
            let (mut left, mut right) = (sine(hz, 0.3, SR), sine(hz, 0.3, SR));
            sub.process(&mut left, &mut right);
            level(&left[SR / 2..], hz / 2.0)
        };
        assert!(run(84.0) > 0.05);
        assert!(run(1_000.0) < 0.001);
    }
}
