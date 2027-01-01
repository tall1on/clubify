/// Schroeder allpass: smears transients in time without colouring the tone.
pub struct Allpass {
    buffer: Box<[f32]>,
    index: usize,
    gain: f64,
}

impl Allpass {
    pub fn new(frames: usize, gain: f64) -> Self {
        Self {
            buffer: vec![0.0; frames.max(1)].into(),
            index: 0,
            gain,
        }
    }

    #[inline(always)]
    pub fn process(&mut self, input: f64) -> f64 {
        let slot = &mut self.buffer[self.index];
        let delayed = f64::from(*slot);
        let stored = input + delayed * self.gain;
        *slot = stored as f32;
        self.index += 1;
        if self.index >= self.buffer.len() {
            self.index = 0;
        }
        delayed - stored * self.gain
    }
}

pub fn frames(ms: f64, sample_rate: f64) -> usize {
    ((ms / 1_000.0 * sample_rate).round() as usize).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allpass_keeps_the_energy_of_an_impulse() {
        let mut allpass = Allpass::new(37, 0.62);
        let energy: f64 = (0..10_000)
            .map(|i| allpass.process(if i == 0 { 1.0 } else { 0.0 }).powi(2))
            .sum();
        assert!((energy - 1.0).abs() < 1e-5, "{energy}");
    }
}
