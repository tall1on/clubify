use super::pole_hz;

const DELAY_SECONDS: f64 = 0.00027;
const SHADOW_HZ: f64 = 1_100.0;
const MAX_GAIN: f64 = 0.5;

/// Lets each ear hear the opposite PA stack: slightly later and without the
/// treble the head blocks. On headphones this moves the mix out of the head and
/// in front of the listener; on speakers it only narrows the image a little.
pub struct Crossfeed {
    gain: f64,
    delay: Box<[[f32; 2]]>,
    index: usize,
    state: [f64; 2],
    pole: f64,
}

impl Crossfeed {
    pub fn new(sample_rate: f64) -> Self {
        let frames = ((DELAY_SECONDS * sample_rate).round() as usize).max(1);
        Self {
            gain: 0.0,
            delay: vec![[0.0; 2]; frames].into(),
            index: 0,
            state: [0.0; 2],
            pole: pole_hz(SHADOW_HZ, sample_rate),
        }
    }

    pub fn set_amount(&mut self, amount: f64) {
        self.gain = amount.clamp(0.0, 1.0) * MAX_GAIN;
    }

    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            let slot = &mut self.delay[self.index];
            self.state[0] += (f64::from(slot[0]) - self.state[0]) * self.pole;
            self.state[1] += (f64::from(slot[1]) - self.state[1]) * self.pole;
            *slot = [*l, *r];
            self.index += 1;
            if self.index >= self.delay.len() {
                self.index = 0;
            }
            // Subtracting the low-passed own channel keeps centred bass and
            // vocals at their original level; only the difference shrinks.
            let side = (self.state[1] - self.state[0]) * self.gain;
            *l = (f64::from(*l) + side) as f32;
            *r = (f64::from(*r) - side) as f32;
        }
    }
}
