use super::{
    biquad::{Biquad, Coefficients, StereoBiquad},
    compressor::Compressor,
    crossfeed::Crossfeed,
    db_to_gain,
    early_reflections::EarlyReflections,
    limiter::Limiter,
    pole_hz, pole_seconds,
    reverb::Reverb,
    saturation::Saturation,
    sub_harmonics::SubHarmonics,
};

/// Parameters glide once per block, so blocks must stay short.
pub const MAX_BLOCK: usize = 256;
/// Share of the remaining distance a parameter covers in 256 frames at 48 kHz.
const SMOOTHING: f64 = 0.18;
const HEADROOM_TRIM: f64 = 0.5;
const HEADROOM_MAKEUP: f64 = 2.0;
const DUCK_LOWPASS_HZ: f64 = 150.0;
const DUCK_ATTACK_SECONDS: f64 = 0.004;
const DUCK_RELEASE_SECONDS: f64 = 0.12;
const DUCK_DEPTH: f64 = 0.6;
// Reflections and reverb both return unit energy, so these are real
// reflected-to-direct ratios.
const EARLY_GAIN: f64 = 1.5;
const LATE_GAIN: f64 = 1.1;
/// Subs are summed to mono below this, as on any club system.
const MONO_BASS_HZ: f64 = 110.0;
/// The room gets the bass too; without it the low end never leaves the speaker.
const SEND_HIGH_PASS_HZ: f64 = 38.0;
const SEND_LOW_PASS_HZ: f64 = 7_500.0;
const SEND_BASS_HZ: f64 = 160.0;
const SEND_BASS_DB: f64 = -3.0;
const SEND_Q: f64 = 0.5;
// The PA stays bright and only the room is dark: the direct sound gets a shallow
// shelf, never a low-pass, so the top octave of a lossless source survives.
const AIR_OPEN_HZ: f64 = 20_000.0;
const AIR_DB_PER_OCTAVE: f64 = 3.5;

/// Mirrors `DspParams` in `src/shared/types.ts`, which also owns the ranges.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DspParams {
    pub effects_enabled: bool,
    pub input_gain_db: f64,
    pub bass_db: f64,
    pub bass_frequency: f64,
    pub sub_harmonics: f64,
    pub low_mid_cut_db: f64,
    pub low_mid_frequency: f64,
    pub presence_db: f64,
    pub presence_frequency: f64,
    pub air_damping_hz: f64,
    pub width: f64,
    pub distance: f64,
    pub saturation: f64,
    pub compression: f64,
    pub threshold_db: f64,
    pub ratio: f64,
    pub early_reflections: f64,
    pub reverb_mix: f64,
    pub reverb_size: f64,
    pub reverb_damping: f64,
    pub reverb_predelay_ms: f64,
    pub reverb_duck: f64,
    pub output_gain_db: f64,
}

impl Default for DspParams {
    /// Effects off: the signal passes through untouched.
    fn default() -> Self {
        Self {
            effects_enabled: false,
            input_gain_db: 0.0,
            bass_db: 0.0,
            bass_frequency: 90.0,
            sub_harmonics: 0.0,
            low_mid_cut_db: 0.0,
            low_mid_frequency: 350.0,
            presence_db: 0.0,
            presence_frequency: 1_800.0,
            air_damping_hz: 20_000.0,
            width: 1.0,
            distance: 0.0,
            saturation: 0.0,
            compression: 0.0,
            threshold_db: -20.0,
            ratio: 3.0,
            early_reflections: 0.0,
            reverb_mix: 0.0,
            reverb_size: 0.6,
            reverb_damping: 0.45,
            reverb_predelay_ms: 20.0,
            reverb_duck: 0.0,
            output_gain_db: 0.0,
        }
    }
}

const SMOOTHED: usize = 21;

/// Current values of every parameter that glides towards its target.
#[derive(Clone, Copy, PartialEq)]
struct Smoothed {
    input_gain: f64,
    bass_db: f64,
    bass_frequency: f64,
    sub_harmonics: f64,
    low_mid_cut_db: f64,
    low_mid_frequency: f64,
    presence_db: f64,
    presence_frequency: f64,
    air_damping_hz: f64,
    width: f64,
    distance: f64,
    saturation: f64,
    early_reflections: f64,
    reverb_mix: f64,
    reverb_size: f64,
    reverb_damping: f64,
    reverb_predelay_ms: f64,
    reverb_duck: f64,
    output_gain: f64,
    wet: f64,
    compression: f64,
}

impl Smoothed {
    fn target(params: &DspParams) -> Self {
        Self {
            input_gain: db_to_gain(params.input_gain_db),
            bass_db: params.bass_db,
            bass_frequency: params.bass_frequency,
            sub_harmonics: params.sub_harmonics,
            low_mid_cut_db: params.low_mid_cut_db,
            low_mid_frequency: params.low_mid_frequency,
            presence_db: params.presence_db,
            presence_frequency: params.presence_frequency,
            air_damping_hz: params.air_damping_hz,
            width: params.width,
            distance: params.distance,
            saturation: params.saturation,
            early_reflections: params.early_reflections,
            reverb_mix: params.reverb_mix,
            reverb_size: params.reverb_size,
            reverb_damping: params.reverb_damping,
            reverb_predelay_ms: params.reverb_predelay_ms,
            reverb_duck: params.reverb_duck,
            output_gain: db_to_gain(params.output_gain_db),
            wet: if params.effects_enabled { 1.0 } else { 0.0 },
            compression: params.compression,
        }
    }

    fn values(&mut self) -> [&mut f64; SMOOTHED] {
        [
            &mut self.input_gain,
            &mut self.bass_db,
            &mut self.bass_frequency,
            &mut self.sub_harmonics,
            &mut self.low_mid_cut_db,
            &mut self.low_mid_frequency,
            &mut self.presence_db,
            &mut self.presence_frequency,
            &mut self.air_damping_hz,
            &mut self.width,
            &mut self.distance,
            &mut self.saturation,
            &mut self.early_reflections,
            &mut self.reverb_mix,
            &mut self.reverb_size,
            &mut self.reverb_damping,
            &mut self.reverb_predelay_ms,
            &mut self.reverb_duck,
            &mut self.output_gain,
            &mut self.wet,
            &mut self.compression,
        ]
    }

    fn glide(&mut self, mut target: Self, coefficient: f64) {
        for (value, target) in self.values().into_iter().zip(target.values()) {
            *value += (*target - *value) * coefficient;
            // Land exactly, so a settled chain stops recomputing filters.
            if (*target - *value).abs() <= target.abs().max(1.0) * 1e-7 {
                *value = *target;
            }
        }
    }
}

type Block = [[f32; MAX_BLOCK]; 2];

pub struct DspChain {
    sample_rate: f64,
    params: DspParams,
    target: Smoothed,
    now: Smoothed,
    /// The dry path is delayed to stay aligned with the limiter look-ahead.
    dry_delay: Box<[[f32; 2]]>,
    dry_index: usize,
    dry: Block,
    send: Block,
    early: Block,
    late: Block,
    high_pass: StereoBiquad,
    sub_harmonics: SubHarmonics,
    bass_shelf: StereoBiquad,
    bass_peak: StereoBiquad,
    low_mid_peak: StereoBiquad,
    presence_peak: StereoBiquad,
    air_damping: StereoBiquad,
    saturation: Saturation,
    compressor: Compressor,
    send_high_pass: StereoBiquad,
    send_low_pass: StereoBiquad,
    send_bass_shelf: StereoBiquad,
    side_high_pass: Biquad,
    crossfeed: Crossfeed,
    early_reflections: EarlyReflections,
    reverb: Reverb,
    limiter: Limiter,
    duck_low_pass: f64,
    duck_attack: f64,
    duck_release: f64,
    duck_state: f64,
    duck_envelope: f64,
}

impl DspChain {
    pub fn new(sample_rate: f64, params: DspParams) -> Self {
        let limiter = Limiter::new(sample_rate);
        let mut chain = Self {
            sample_rate,
            params,
            target: Smoothed::target(&params),
            now: Smoothed::target(&params),
            dry_delay: vec![[0.0; 2]; limiter.latency()].into(),
            dry_index: 0,
            dry: [[0.0; MAX_BLOCK]; 2],
            send: [[0.0; MAX_BLOCK]; 2],
            early: [[0.0; MAX_BLOCK]; 2],
            late: [[0.0; MAX_BLOCK]; 2],
            high_pass: StereoBiquad::new(Coefficients::high_pass(sample_rate, 26.0)),
            sub_harmonics: SubHarmonics::new(sample_rate),
            bass_shelf: StereoBiquad::identity(),
            bass_peak: StereoBiquad::identity(),
            low_mid_peak: StereoBiquad::identity(),
            presence_peak: StereoBiquad::identity(),
            air_damping: StereoBiquad::identity(),
            saturation: Saturation::new(sample_rate),
            compressor: Compressor::new(sample_rate),
            send_high_pass: StereoBiquad::new(Coefficients::high_pass(
                sample_rate,
                SEND_HIGH_PASS_HZ,
            )),
            send_low_pass: StereoBiquad::identity(),
            send_bass_shelf: StereoBiquad::new(Coefficients::low_shelf(
                sample_rate,
                SEND_BASS_HZ,
                SEND_BASS_DB,
            )),
            side_high_pass: Biquad::new(Coefficients::high_pass(sample_rate, MONO_BASS_HZ)),
            crossfeed: Crossfeed::new(sample_rate),
            early_reflections: EarlyReflections::new(sample_rate),
            reverb: Reverb::new(sample_rate),
            limiter,
            duck_low_pass: pole_hz(DUCK_LOWPASS_HZ, sample_rate),
            duck_attack: pole_seconds(DUCK_ATTACK_SECONDS, sample_rate),
            duck_release: pole_seconds(DUCK_RELEASE_SECONDS, sample_rate),
            duck_state: 0.0,
            duck_envelope: 0.0,
        };
        chain.apply_parameters();
        chain
    }

    pub fn latency(&self) -> usize {
        self.dry_delay.len()
    }

    pub fn set_params(&mut self, params: DspParams) {
        self.params = params;
        self.target = Smoothed::target(&params);
    }

    /// Processes up to `MAX_BLOCK` frames in place.
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let frames = left.len();
        assert!(frames <= MAX_BLOCK && right.len() == frames);
        if frames == 0 {
            return;
        }
        for index in 0..frames {
            let slot = &mut self.dry_delay[self.dry_index];
            let delayed = std::mem::replace(slot, [left[index], right[index]]);
            self.dry[0][index] = delayed[0];
            self.dry[1][index] = delayed[1];
            self.dry_index += 1;
            if self.dry_index >= self.dry_delay.len() {
                self.dry_index = 0;
            }
        }

        let previous_wet = self.now.wet;
        if self.now != self.target {
            let blocks = frames as f64 * 48_000.0 / (MAX_BLOCK as f64 * self.sample_rate);
            self.now
                .glide(self.target, 1.0 - (1.0 - SMOOTHING).powf(blocks));
            self.apply_parameters();
        }

        let input_gain = self.now.input_gain * HEADROOM_TRIM;
        for sample in left.iter_mut().chain(right.iter_mut()) {
            *sample = (f64::from(*sample) * input_gain) as f32;
        }

        self.high_pass.process(left, right);
        self.sub_harmonics.process(left, right);
        self.bass_shelf.process(left, right);
        self.bass_peak.process(left, right);
        self.low_mid_peak.process(left, right);
        self.presence_peak.process(left, right);
        self.air_damping.process(left, right);
        self.saturation.process(left, right);
        self.compressor.process(left, right);

        let has_room = self.now.reverb_mix > 0.0005;
        let [send_left, send_right] = &mut self.send;
        let (send_left, send_right) = (&mut send_left[..frames], &mut send_right[..frames]);
        send_left.copy_from_slice(left);
        send_right.copy_from_slice(right);
        self.send_high_pass.process(send_left, send_right);
        self.send_low_pass.process(send_left, send_right);
        self.send_bass_shelf.process(send_left, send_right);

        let width = self.now.width;
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            let (in_left, in_right) = (f64::from(*l), f64::from(*r));
            let mid = (in_left + in_right) * 0.5;
            let side = self.side_high_pass.process((in_left - in_right) * 0.5) * width;
            *l = (mid + side) as f32;
            *r = (mid - side) as f32;
        }
        self.crossfeed.process(left, right);

        if has_room {
            let [early_left, early_right] = &mut self.early;
            self.early_reflections.process(
                [send_left, send_right],
                [&mut early_left[..frames], &mut early_right[..frames]],
            );
            let [late_left, late_right] = &mut self.late;
            self.reverb.process(
                [send_left, send_right],
                [&mut late_left[..frames], &mut late_right[..frames]],
            );
        } else {
            self.early = [[0.0; MAX_BLOCK]; 2];
            self.late = [[0.0; MAX_BLOCK]; 2];
        }
        self.mix_room(left, right);

        let output_gain = self.now.output_gain * HEADROOM_MAKEUP;
        for sample in left.iter_mut().chain(right.iter_mut()) {
            *sample = (f64::from(*sample) * output_gain) as f32;
        }
        self.limiter.process(left, right);

        // The effects keep running behind a bypass, so they are warm when they
        // return, and the fade moves every sample so it cannot click.
        let wet = self.now.wet;
        if wet < 1.0 || previous_wet < 1.0 {
            let step = (wet - previous_wet) / frames as f64;
            for (samples, dry) in [left, right].into_iter().zip(&self.dry) {
                for (index, (sample, dry)) in samples.iter_mut().zip(dry).enumerate() {
                    let wet = previous_wet + step * (index + 1) as f64;
                    *sample = (f64::from(*dry) * (1.0 - wet) + f64::from(*sample) * wet) as f32;
                }
            }
        }
    }

    /// Adds reflections and reverb. The room steps back while the kick hits and
    /// blooms right after it.
    fn mix_room(&mut self, left: &mut [f32], right: &mut [f32]) {
        let distance = self.now.distance;
        let mix = self.now.reverb_mix;
        let direct_gain = 1.0 - 0.3 * distance;
        let early_gain = self.now.early_reflections * EARLY_GAIN * (0.7 + 0.6 * distance) * mix;
        let late_gain = LATE_GAIN * (0.7 + 0.6 * distance) * mix;
        let duck_depth = self.now.reverb_duck * DUCK_DEPTH;
        for (index, (l, r)) in left.iter_mut().zip(right.iter_mut()).enumerate() {
            let (direct_left, direct_right) = (f64::from(*l), f64::from(*r));
            let mono = (direct_left + direct_right) * 0.5;
            self.duck_state += (mono - self.duck_state) * self.duck_low_pass;
            let magnitude = self.duck_state.abs();
            let pole = if magnitude > self.duck_envelope {
                self.duck_attack
            } else {
                self.duck_release
            };
            self.duck_envelope += (magnitude - self.duck_envelope) * pole;
            let duck = 1.0 - duck_depth * (self.duck_envelope * 3.0).min(1.0);
            let room = |channel: usize| {
                (f64::from(self.early[channel][index]) * early_gain
                    + f64::from(self.late[channel][index]) * late_gain)
                    * duck
            };
            *l = (direct_left * direct_gain + room(0)) as f32;
            *r = (direct_right * direct_gain + room(1)) as f32;
        }
    }

    fn apply_parameters(&mut self) {
        let rate = self.sample_rate;
        let now = &self.now;
        let air_cutoff = (now.air_damping_hz * (1.0 - 0.3 * now.distance))
            .max(3_000.0)
            .min(rate * 0.45);
        self.bass_shelf.set(Coefficients::low_shelf(
            rate,
            (now.bass_frequency * 1.9).min(400.0),
            now.bass_db * 0.45,
        ));
        self.bass_peak.set(Coefficients::peaking(
            rate,
            now.bass_frequency,
            now.bass_db * 0.55,
            1.1,
        ));
        self.low_mid_peak.set(Coefficients::peaking(
            rate,
            now.low_mid_frequency,
            now.low_mid_cut_db,
            1.0,
        ));
        self.presence_peak.set(Coefficients::peaking(
            rate,
            now.presence_frequency,
            now.presence_db,
            0.9,
        ));
        self.air_damping.set(Coefficients::high_shelf(
            rate,
            air_cutoff,
            -AIR_DB_PER_OCTAVE * (AIR_OPEN_HZ / air_cutoff).log2().max(0.0),
        ));
        self.send_low_pass.set(Coefficients::low_pass(
            rate,
            SEND_LOW_PASS_HZ.min(air_cutoff * 0.75),
            SEND_Q,
        ));
        self.sub_harmonics.set_amount(now.sub_harmonics);
        self.crossfeed.set_amount(now.distance);
        self.saturation.set_amount(now.saturation);
        self.compressor
            .configure(now.compression, self.params.threshold_db, self.params.ratio);
        self.reverb
            .configure(now.reverb_size, now.reverb_damping, now.reverb_predelay_ms);
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;

    fn club() -> DspParams {
        DspParams {
            effects_enabled: true,
            bass_db: 9.0,
            bass_frequency: 56.0,
            sub_harmonics: 0.4,
            low_mid_cut_db: -2.5,
            presence_db: 2.5,
            air_damping_hz: 13_000.0,
            width: 0.75,
            distance: 0.45,
            saturation: 0.35,
            compression: 0.5,
            threshold_db: -24.0,
            early_reflections: 0.8,
            reverb_mix: 0.42,
            reverb_size: 0.36,
            reverb_duck: 0.5,
            output_gain_db: -3.5,
            ..DspParams::default()
        }
    }

    fn run(chain: &mut DspChain, input: &[f32]) -> Vec<f32> {
        let (mut left, mut right) = (input.to_vec(), input.to_vec());
        for (l, r) in left.chunks_mut(MAX_BLOCK).zip(right.chunks_mut(MAX_BLOCK)) {
            chain.process(l, r);
        }
        left
    }

    #[test]
    fn bypass_is_bit_exact_apart_from_the_lookahead_delay() {
        let params = DspParams {
            effects_enabled: false,
            ..club()
        };
        let mut chain = DspChain::new(SR as f64, params);
        let input = sine(440.0, 0.7, SR / 2);
        let output = run(&mut chain, &input);
        let delay = chain.latency();
        assert!(output[..delay].iter().all(|s| *s == 0.0));
        assert_eq!(output[delay..], input[..input.len() - delay]);
    }

    #[test]
    fn toggling_the_effects_does_not_click() {
        let mut chain = DspChain::new(SR as f64, club());
        let tone = sine(200.0, 0.3, SR * 3);
        let mut output = run(&mut chain, &tone[..SR]);
        for effects_enabled in [false, true] {
            chain.set_params(DspParams {
                effects_enabled,
                ..club()
            });
            output.extend(run(&mut chain, &tone[..SR]));
        }
        // A click is a sharp corner, far above the curvature of the tone itself.
        let corner = output[SR / 2..]
            .windows(3)
            .map(|s| (s[0] - 2.0 * s[1] + s[2]).abs())
            .fold(0.0, f32::max);
        assert!(corner < 2e-3, "{corner}");
    }

    #[test]
    fn stays_bounded_at_every_rate_even_when_overdriven() {
        for rate in [44_100.0, 48_000.0, 96_000.0, 192_000.0] {
            let params = DspParams {
                input_gain_db: 12.0,
                output_gain_db: 9.0,
                reverb_mix: 1.0,
                reverb_size: 0.95,
                saturation: 1.0,
                ..club()
            };
            let output = run(&mut DspChain::new(rate, params), &sine(70.0, 1.5, SR));
            assert!(output.iter().all(|s| s.abs() <= 0.8901), "{rate}");
        }
    }

    #[test]
    fn keeps_the_top_octave_of_a_lossless_source() {
        let params = DspParams {
            reverb_mix: 0.0,
            ..club()
        };
        let gain = |hz: f64| {
            let output = run(&mut DspChain::new(SR as f64, params), &sine(hz, 0.02, SR));
            db(rms(&output[SR / 2..]) / 0.02)
        };
        assert!(gain(16_000.0) - gain(1_000.0) > -5.0);
    }

    #[test]
    fn puts_the_bass_into_the_room_too() {
        for hz in [63.0, 1_000.0] {
            let mut input = sine(hz, 0.02, SR);
            input[SR / 2..].fill(0.0);
            let output = run(&mut DspChain::new(SR as f64, club()), &input);
            let tail = db(rms(&output[SR * 6 / 10..SR * 7 / 10]) / rms(&output[SR / 4..SR / 2]));
            assert!((-26.0..-6.0).contains(&tail), "{hz} Hz tail {tail}");
        }
    }

    #[test]
    fn block_size_does_not_change_a_settled_sound() {
        let input = sine(200.0, 0.2, SR / 2);
        let whole = run(&mut DspChain::new(SR as f64, club()), &input);
        let mut chain = DspChain::new(SR as f64, club());
        let (mut left, mut right) = (input.clone(), input);
        for (l, r) in left.chunks_mut(97).zip(right.chunks_mut(97)) {
            chain.process(l, r);
        }
        assert_eq!(whole, left);
    }
}
