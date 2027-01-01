//! The club effect chain. After construction nothing in here allocates, locks, or
//! calls into the system, so a block always takes about the same time.
//!
//! Part of Clubify (GPL-3.0), not of the MIT-licensed upstream crate.

mod biquad;
mod chain;
mod compressor;
mod crossfeed;
mod delay;
mod early_reflections;
pub mod fir;
mod limiter;
mod reverb;
mod saturation;
mod sub_harmonics;

pub use chain::{DspChain, DspParams, MAX_BLOCK};

/// True when the AVX2 build of the hot loops may run on this CPU.
///
/// The same Rust source is compiled twice: once for baseline x86-64, which every
/// 64-bit PC supports, and once with AVX2 enabled. Rust never fuses or reorders
/// float operations on its own, so both builds return identical samples.
#[inline]
pub(crate) fn has_avx2() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::arch::is_x86_feature_detected!("avx2")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}

/// One-pole smoothing coefficient for a cutoff frequency.
fn pole_hz(hz: f64, sample_rate: f64) -> f64 {
    1.0 - (-std::f64::consts::TAU * hz / sample_rate).exp()
}

/// One-pole smoothing coefficient for a time constant.
fn pole_seconds(seconds: f64, sample_rate: f64) -> f64 {
    1.0 - (-1.0 / (seconds * sample_rate)).exp()
}

fn db_to_gain(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

#[cfg(test)]
pub(crate) mod testing {
    pub const SR: usize = 48_000;

    pub fn sine(hz: f64, amplitude: f64, frames: usize) -> Vec<f32> {
        (0..frames)
            .map(|i| ((std::f64::consts::TAU * hz * i as f64 / SR as f64).sin() * amplitude) as f32)
            .collect()
    }

    pub fn rms(samples: &[f32]) -> f64 {
        let power: f64 = samples.iter().map(|s| f64::from(*s).powi(2)).sum();
        (power / samples.len() as f64).sqrt()
    }

    /// Amplitude of one frequency; `samples` must span whole cycles.
    pub fn level(samples: &[f32], hz: f64) -> f64 {
        let (mut re, mut im) = (0.0, 0.0);
        for (i, sample) in samples.iter().enumerate() {
            let angle = std::f64::consts::TAU * hz * i as f64 / SR as f64;
            re += f64::from(*sample) * angle.cos();
            im += f64::from(*sample) * angle.sin();
        }
        2.0 * f64::hypot(re, im) / samples.len() as f64
    }

    pub fn db(ratio: f64) -> f64 {
        20.0 * ratio.max(1e-20).log10()
    }
}
