use super::{
    delay::{frames, Allpass},
    has_avx2, pole_hz,
};
use std::f64::consts::TAU;

const LINES: usize = 16;
const LINE_TIMES_MS: [f64; LINES] = [
    29.3, 31.9, 34.7, 37.1, 40.3, 43.3, 46.1, 49.9, 53.3, 56.9, 60.1, 64.3, 68.9, 73.1, 78.7, 83.9,
];
const DIFFUSION_TIMES_MS: [[f64; 4]; 2] = [[4.77, 7.13, 10.7, 13.9], [5.21, 6.79, 11.3, 13.1]];
const DIFFUSION_GAIN: f64 = 0.62;
const MAX_PREDELAY_MS: f64 = 60.0;
const MIN_SIZE_SCALE: f64 = 0.7;
const SIZE_SCALE_RANGE: f64 = 0.6;
const MODULATION_DEPTH_MS: f64 = 0.3;
const DELAY_SMOOTHING: f64 = 0.001;
const PREDELAY_SMOOTHING: f64 = 0.0006;
const MOD_TABLE_SIZE: usize = 2_048;
/// Concrete barely absorbs bass, so the low end of a club rings longer.
const BASS_RATIO: f64 = 1.35;
const BASS_HZ: f64 = 220.0;
const MAX_DAMPING_HZ: f64 = 13_000.0;
const DAMPING_RANGE: f64 = 0.82;
// Alternating signs keep the lines from summing into a comb.
const OUTPUT_SIGN: [f32; LINES] = signs(2);
const INPUT_SIGN: [f32; LINES] = signs(4);

const fn signs(bit: usize) -> [f32; LINES] {
    let mut signs = [1.0; LINES];
    let mut line = 0;
    while line < LINES {
        if line & bit != 0 {
            signs[line] = -1.0;
        }
        line += 1;
    }
    signs
}

/// Sixteen-line feedback delay network with a true stereo input. The per-line
/// state is kept as structure-of-arrays so the decay filters and the mixing
/// matrix run on whole SIMD registers.
pub struct Reverb {
    sample_rate: f64,
    lines: [Box<[f32]>; LINES],
    /// All lines share one power-of-two size and write position.
    mask: usize,
    write: usize,
    delay: [f64; LINES],
    delay_target: [f64; LINES],
    phase: [f64; LINES],
    phase_step: [f64; LINES],
    mod_table: Box<[f64]>,
    bass_state: [f32; LINES],
    damp_state: [f32; LINES],
    mid_gain: [f32; LINES],
    bass_extra: [f32; LINES],
    bass_pole: f32,
    damp_pole: f32,
    input_gain: f64,
    predelay: Box<[[f32; 2]]>,
    predelay_write: usize,
    predelay_current: f64,
    predelay_target: f64,
    diffusion: [[Allpass; 4]; 2],
}

impl Reverb {
    pub fn new(sample_rate: f64) -> Self {
        let depth = (MODULATION_DEPTH_MS / 1_000.0 * sample_rate)
            .round()
            .max(1.0);
        let longest = frames(
            LINE_TIMES_MS[LINES - 1] * (MIN_SIZE_SCALE + SIZE_SCALE_RANGE),
            sample_rate,
        );
        let size = (longest + depth as usize + 3).next_power_of_two();
        let table = MOD_TABLE_SIZE as f64;
        let mut reverb = Self {
            sample_rate,
            lines: std::array::from_fn(|_| vec![0.0; size].into()),
            mask: size - 1,
            write: 0,
            delay: [0.0; LINES],
            delay_target: [0.0; LINES],
            phase: std::array::from_fn(|line| line as f64 / LINES as f64 * table),
            phase_step: std::array::from_fn(|line| {
                (0.13 + line as f64 * 0.017) * table / sample_rate
            }),
            mod_table: (0..MOD_TABLE_SIZE)
                .map(|i| ((TAU * i as f64 / table).sin() * 0.5 + 0.5) * depth)
                .collect(),
            bass_state: [0.0; LINES],
            damp_state: [0.0; LINES],
            mid_gain: [0.0; LINES],
            bass_extra: [0.0; LINES],
            bass_pole: pole_hz(BASS_HZ, sample_rate) as f32,
            damp_pole: 1.0,
            input_gain: 0.0,
            predelay: vec![[0.0; 2]; frames(MAX_PREDELAY_MS, sample_rate) + 2].into(),
            predelay_write: 0,
            predelay_current: 0.0,
            predelay_target: 0.0,
            diffusion: DIFFUSION_TIMES_MS
                .map(|times| times.map(|ms| Allpass::new(frames(ms, sample_rate), DIFFUSION_GAIN))),
        };
        reverb.configure(0.6, 0.45, 20.0);
        reverb.settle();
        reverb
    }

    pub fn configure(&mut self, size: f64, damping: f64, predelay_ms: f64) {
        let size = size.clamp(0.2, 0.95);
        let damping_hz = MAX_DAMPING_HZ * (1.0 - DAMPING_RANGE * damping.clamp(0.0, 1.0));
        self.damp_pole = pole_hz(damping_hz, self.sample_rate) as f32;
        self.predelay_target = (predelay_ms / 1_000.0 * self.sample_rate)
            .round()
            .clamp(0.0, (self.predelay.len() - 2) as f64);

        let scale = MIN_SIZE_SCALE + size * SIZE_SCALE_RANGE;
        let rt60 = 0.35 + size * 1.7;
        let mut loss = 0.0;
        for (line, time_ms) in LINE_TIMES_MS.iter().enumerate() {
            let seconds = time_ms * scale / 1_000.0;
            let mid = 10f64.powf(-3.0 * seconds / rt60);
            let bass = 10f64.powf(-3.0 * seconds / (rt60 * BASS_RATIO));
            loss += 1.0 - mid * mid;
            self.mid_gain[line] = mid as f32;
            self.bass_extra[line] = (bass - mid) as f32;
            self.delay_target[line] = (seconds * self.sample_rate).round().max(1.0);
        }
        // Unit energy for any decay time: size changes the room, not its level.
        self.input_gain = (2.0 * loss).sqrt() / LINES as f64;
    }

    /// Jumps to the configured delays instead of gliding there.
    fn settle(&mut self) {
        self.delay = self.delay_target;
        self.predelay_current = self.predelay_target;
    }

    pub fn process(&mut self, send: [&[f32]; 2], wet: [&mut [f32]; 2]) {
        #[cfg(target_arch = "x86_64")]
        if has_avx2() {
            // SAFETY: the CPU feature was just verified at runtime.
            return unsafe { self.process_avx2(send, wet) };
        }
        self.process_any(send, wet);
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    fn process_avx2(&mut self, send: [&[f32]; 2], wet: [&mut [f32]; 2]) {
        self.process_any(send, wet);
    }

    // Indexed loops over whole arrays are what the compiler vectorizes best.
    #[allow(clippy::needless_range_loop)]
    #[inline(always)]
    fn process_any(&mut self, send: [&[f32]; 2], wet: [&mut [f32]; 2]) {
        let [wet_left, wet_right] = wet;
        let inputs = send[0].iter().zip(send[1]);
        let outputs = wet_left.iter_mut().zip(wet_right.iter_mut());
        for ((in_left, in_right), (out_left, out_right)) in inputs.zip(outputs) {
            let input = self.diffuse([*in_left, *in_right]);
            let taps = self.read_lines();

            let mut signed = [0.0f32; LINES];
            for line in 0..LINES {
                signed[line] = taps[line] * OUTPUT_SIGN[line];
            }
            let (mut left, mut right) = (0.0, 0.0);
            for pair in signed.chunks_exact(2) {
                left += pair[0];
                right += pair[1];
            }
            *out_left = left;
            *out_right = right;

            // Loop loss per pass: longest in the bass, shortest in the treble.
            for line in 0..LINES {
                self.bass_state[line] += (taps[line] - self.bass_state[line]) * self.bass_pole;
                let shaped = taps[line] * self.mid_gain[line]
                    + self.bass_state[line] * self.bass_extra[line];
                self.damp_state[line] += (shaped - self.damp_state[line]) * self.damp_pole;
            }
            let mut mixed = self.damp_state;
            hadamard(&mut mixed);

            for (line, buffer) in self.lines.iter_mut().enumerate() {
                buffer[self.write] = input[line & 1] * INPUT_SIGN[line] + mixed[line] * 0.25;
            }
            self.write = (self.write + 1) & self.mask;
        }
    }

    #[inline(always)]
    fn diffuse(&mut self, input: [f32; 2]) -> [f32; 2] {
        let size = self.predelay.len();
        self.predelay[self.predelay_write] = input;
        self.predelay_current +=
            (self.predelay_target - self.predelay_current) * PREDELAY_SMOOTHING;
        let whole = self.predelay_current as usize;
        let fraction = self.predelay_current - whole as f64;
        let newer = (self.predelay_write + size - whole) % size;
        let older = if newer == 0 { size - 1 } else { newer - 1 };
        self.predelay_write = (self.predelay_write + 1) % size;
        std::array::from_fn(|channel| {
            let mut sample = f64::from(self.predelay[newer][channel]) * (1.0 - fraction)
                + f64::from(self.predelay[older][channel]) * fraction;
            for allpass in &mut self.diffusion[channel] {
                sample = allpass.process(sample);
            }
            (sample * self.input_gain) as f32
        })
    }

    #[inline(always)]
    fn read_lines(&mut self) -> [f32; LINES] {
        std::array::from_fn(|line| {
            self.delay[line] += (self.delay_target[line] - self.delay[line]) * DELAY_SMOOTHING;
            self.phase[line] += self.phase_step[line];
            if self.phase[line] >= MOD_TABLE_SIZE as f64 {
                self.phase[line] -= MOD_TABLE_SIZE as f64;
            }
            let modulation = self.mod_table[self.phase[line] as usize & (MOD_TABLE_SIZE - 1)];
            let delay = self.delay[line] + modulation;
            let whole = delay as usize;
            let fraction = (delay - whole as f64) as f32;
            let buffer = &self.lines[line];
            let newer = buffer[self.write.wrapping_sub(whole) & self.mask];
            let older = buffer[self.write.wrapping_sub(whole + 1) & self.mask];
            newer + (older - newer) * fraction
        })
    }
}

#[inline(always)]
fn hadamard(vector: &mut [f32; LINES]) {
    let mut stride = 1;
    while stride < LINES {
        let input = *vector;
        for index in 0..LINES {
            let partner = input[index ^ stride];
            vector[index] = if index & stride == 0 {
                input[index] + partner
            } else {
                partner - input[index]
            };
        }
        stride *= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;

    fn impulse_response(size: f64, avx2: bool) -> [Vec<f32>; 2] {
        let mut reverb = Reverb::new(SR as f64);
        reverb.configure(size, 0.4, 20.0);
        reverb.settle();
        let mut send = vec![0.0f32; SR * 2];
        send[0] = 1.0;
        let (mut left, mut right) = (vec![0.0; SR * 2], vec![0.0; SR * 2]);
        if avx2 {
            reverb.process([&send, &send], [&mut left, &mut right]);
        } else {
            reverb.process_any([&send, &send], [&mut left, &mut right]);
        }
        [left, right]
    }

    #[test]
    fn decays_and_keeps_its_level_when_the_size_changes() {
        let energy = |samples: &[f32]| samples.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>();
        let [small, _] = impulse_response(0.3, true);
        let [large, _] = impulse_response(0.9, true);
        assert!(db((energy(&small) / energy(&large)).sqrt()).abs() < 2.0);
        assert!(energy(&large[SR..]) > 0.0);
        assert!(energy(&large[SR..]) < energy(&large[..SR]) * 0.1);
        assert!(energy(&small[SR..]) < energy(&large[SR..]));
    }

    #[test]
    fn simd_and_baseline_builds_return_identical_samples() {
        assert!(impulse_response(0.6, true) == impulse_response(0.6, false));
    }
}
