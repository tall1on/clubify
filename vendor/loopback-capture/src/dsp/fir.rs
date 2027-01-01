//! Polyphase Kaiser-windowed sinc for sample rate conversion.

use super::has_avx2;
use std::f64::consts::PI;

pub const TAPS: usize = 64;
pub const HALF: usize = TAPS / 2;
/// A multiple of 160, so 44.1 -> 48 kHz lands exactly on a phase every time and
/// needs no interpolation between kernels.
const PHASES: usize = 640;
const CUTOFF: f64 = 0.95;
const KAISER_BETA: f64 = 8.6;
const LANES: usize = 8;

pub struct Kernel {
    rows: Box<[[f32; TAPS]]>,
}

impl Kernel {
    /// `ratio` is destination rate / source rate; below one the cutoff moves
    /// down with the destination Nyquist frequency.
    pub fn new(ratio: f64) -> Self {
        let cutoff = 0.5 * CUTOFF * ratio.min(1.0);
        let i0_beta = bessel_i0(KAISER_BETA);
        let rows = (0..=PHASES)
            .map(|phase| {
                let fraction = phase as f64 / PHASES as f64;
                let row: [f64; TAPS] = std::array::from_fn(|tap| {
                    let distance = HALF as f64 - 1.0 - tap as f64 + fraction;
                    let edge = 1.0 - (distance / HALF as f64).powi(2);
                    if edge <= 0.0 {
                        return 0.0;
                    }
                    let window = bessel_i0(KAISER_BETA * edge.sqrt()) / i0_beta;
                    let angle = 2.0 * PI * cutoff * distance;
                    let sinc = if angle.abs() < 1e-9 {
                        1.0
                    } else {
                        angle.sin() / angle
                    };
                    sinc * window
                });
                let sum: f64 = row.iter().sum();
                row.map(|weight| (weight / sum) as f32)
            })
            .collect();
        Self { rows }
    }

    /// Interpolates at `fraction` (0..1) between the samples at index
    /// `HALF - 1` and `HALF` of both channels.
    #[inline]
    pub fn sample(&self, left: &[f32; TAPS], right: &[f32; TAPS], fraction: f64) -> [f32; 2] {
        #[cfg(target_arch = "x86_64")]
        if has_avx2() {
            // SAFETY: the CPU feature was just verified at runtime.
            return unsafe { self.sample_avx2(left, right, fraction) };
        }
        self.sample_any(left, right, fraction)
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    fn sample_avx2(&self, left: &[f32; TAPS], right: &[f32; TAPS], fraction: f64) -> [f32; 2] {
        self.sample_any(left, right, fraction)
    }

    #[inline(always)]
    fn sample_any(&self, left: &[f32; TAPS], right: &[f32; TAPS], fraction: f64) -> [f32; 2] {
        let position = fraction.clamp(0.0, 1.0) * PHASES as f64;
        let phase = (position as usize).min(PHASES - 1);
        let blend = position - phase as f64;
        let (near, far) = (&self.rows[phase], &self.rows[phase + 1]);
        let (mut sum_left, mut sum_right) = ([0.0f64; LANES], [0.0f64; LANES]);
        for start in (0..TAPS).step_by(LANES) {
            for lane in 0..LANES {
                let tap = start + lane;
                let weight =
                    f64::from(near[tap]) + (f64::from(far[tap]) - f64::from(near[tap])) * blend;
                sum_left[lane] += f64::from(left[tap]) * weight;
                sum_right[lane] += f64::from(right[tap]) * weight;
            }
        }
        [sum_left, sum_right].map(|lanes| lanes.iter().sum::<f64>() as f32)
    }
}

fn bessel_i0(value: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    for index in 1..64 {
        let ratio = value / 2.0 / f64::from(index);
        term *= ratio * ratio;
        sum += term;
        if term < 1e-12 * sum {
            break;
        }
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;

    #[test]
    fn simd_and_baseline_builds_return_identical_samples() {
        let kernel = Kernel::new(48_000.0 / 44_100.0);
        let left: [f32; TAPS] = sine(7_000.0, 0.7, TAPS).try_into().unwrap();
        let right: [f32; TAPS] = sine(311.0, 0.4, TAPS).try_into().unwrap();
        for step in 0..1_000 {
            let fraction = f64::from(step) / 1_000.0;
            assert_eq!(
                kernel.sample(&left, &right, fraction),
                kernel.sample_any(&left, &right, fraction)
            );
        }
    }
}
