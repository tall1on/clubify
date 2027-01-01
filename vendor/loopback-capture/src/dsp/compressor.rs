use super::{pole_hz, pole_seconds};

const ATTACK_SECONDS: f64 = 0.02;
const RELEASE_SECONDS: f64 = 0.15;
const DETECTOR_SECONDS: f64 = 0.008;
const KNEE_DB: f64 = 6.0;
const MAX_MAKEUP_DB: f64 = 3.0;
const EPSILON: f64 = 1e-9;
/// A PA is limited per band: a loud 808 must not pull the vocals down with it.
const BASS_HZ: f64 = 130.0;
const BASS_IGNORE: f64 = 0.65;

pub struct Compressor {
    amount: f64,
    threshold_db: f64,
    ratio: f64,
    makeup: f64,
    attack: f64,
    release: f64,
    detector_pole: f64,
    bass_pole: f64,
    bass: [f64; 2],
    detector: f64,
    gain: f64,
}

impl Compressor {
    pub fn new(sample_rate: f64) -> Self {
        Self {
            amount: 0.0,
            threshold_db: -20.0,
            ratio: 1.0,
            makeup: 1.0,
            attack: pole_seconds(ATTACK_SECONDS, sample_rate),
            release: pole_seconds(RELEASE_SECONDS, sample_rate),
            detector_pole: pole_seconds(DETECTOR_SECONDS, sample_rate),
            bass_pole: pole_hz(BASS_HZ, sample_rate),
            bass: [0.0; 2],
            detector: 0.0,
            gain: 1.0,
        }
    }

    pub fn configure(&mut self, amount: f64, threshold_db: f64, ratio: f64) {
        self.amount = amount.clamp(0.0, 1.0);
        self.threshold_db = threshold_db;
        self.ratio = 1.0 + (ratio.max(1.0) - 1.0) * self.amount;
        let reduction_db = (-threshold_db).max(0.0) * (1.0 - 1.0 / self.ratio);
        self.makeup = super::db_to_gain((reduction_db * 0.4).min(MAX_MAKEUP_DB));
    }

    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        if self.amount <= 0.0001 || self.ratio <= 1.0001 {
            return;
        }
        let slope = 1.0 - 1.0 / self.ratio;
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            let (in_left, in_right) = (f64::from(*l), f64::from(*r));
            self.bass[0] += (in_left - self.bass[0]) * self.bass_pole;
            self.bass[1] += (in_right - self.bass[1]) * self.bass_pole;
            let key_left = in_left - self.bass[0] * BASS_IGNORE;
            let key_right = in_right - self.bass[1] * BASS_IGNORE;
            let power = (key_left * key_left + key_right * key_right) * 0.5;
            self.detector += (power - self.detector) * self.detector_pole;
            let level_db = 20.0 * (self.detector.max(0.0).sqrt() + EPSILON).log10();
            let over = level_db - self.threshold_db;
            let reduction_db = if over > KNEE_DB / 2.0 {
                over * slope
            } else if over > -KNEE_DB / 2.0 {
                let knee = over + KNEE_DB / 2.0;
                slope * knee * knee / (2.0 * KNEE_DB)
            } else {
                0.0
            };
            let target = if reduction_db > 0.0 {
                super::db_to_gain(-reduction_db)
            } else {
                1.0
            };
            let pole = if target < self.gain {
                self.attack
            } else {
                self.release
            };
            self.gain += (target - self.gain) * pole;
            let gain = self.gain * self.makeup;
            *l = (in_left * gain) as f32;
            *r = (in_right * gain) as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;

    #[test]
    fn reacts_less_to_an_808_than_to_a_vocal_of_the_same_level() {
        let gain = |hz: f64| {
            let mut compressor = Compressor::new(SR as f64);
            compressor.configure(1.0, -24.0, 4.0);
            let input = sine(hz, 0.4, SR);
            let (mut left, mut right) = (input.clone(), input.clone());
            compressor.process(&mut left, &mut right);
            db(rms(&left[SR / 2..]) / rms(&input[SR / 2..]))
        };
        assert!(gain(1_000.0) < -4.0);
        assert!(gain(50.0) > gain(1_000.0) + 3.0);
    }
}
