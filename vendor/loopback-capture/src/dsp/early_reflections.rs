use super::{
    delay::{frames, Allpass},
    pole_hz,
};

type Point = [f64; 3];

// A mid-size club floor in metres: two PA stacks flank the booth and the
// listener stands slightly off-centre, so neither ear hears a mirrored room.
const ROOM: Point = [16.0, 22.0, 4.5];
const STACKS: [Point; 2] = [[4.5, 1.5, 2.2], [11.5, 1.5, 2.2]];
const LISTENER: Point = [8.9, 9.0, 1.7];
/// Side walls, front/back wall, and floor/ceiling (a crowd soaks up the floor).
const REFLECTIVITY: Point = [0.8, 0.82, 0.5];
const SPEED_OF_SOUND: f64 = 343.0;
const MAX_ORDER: i32 = 3;
const TAPS_PER_STACK: usize = 12;
/// Anything earlier combs with the direct sound and reads as a small tiled room.
const MIN_DELAY_MS: f64 = 6.0;
const MAX_DELAY_MS: f64 = 95.0;
const EAR_DISTANCE_M: f64 = 0.18;
const EAR_SHADOW: f64 = 0.55;
const GROUPS: usize = 3;
/// Each bounce loses more treble; taps are grouped by number of bounces.
const DAMPING_HZ: [f64; GROUPS] = [7_500.0, 5_000.0, 3_200.0];
const DIFFUSION_MS: [[f64; 2]; 2] = [[1.31, 2.87], [1.49, 2.63]];
const DIFFUSION_GAIN: f64 = 0.5;

struct Image {
    stack: usize,
    group: usize,
    strength: f64,
    delay_ms: [f64; 2],
    gain: [f64; 2],
}

#[derive(Clone, Copy)]
struct Tap {
    stack: usize,
    delay: usize,
    gain: f32,
}

struct Ear {
    groups: [Vec<Tap>; GROUPS],
    states: [f64; GROUPS],
    diffusion: [Allpass; 2],
}

/// Stereo reflection pattern of the club floor, built with the image-source
/// method.
pub struct EarlyReflections {
    /// One history per PA stack, power-of-two sized.
    history: [Box<[f32]>; 2],
    mask: usize,
    write: usize,
    damping: [f64; GROUPS],
    ears: [Ear; 2],
}

impl EarlyReflections {
    pub fn new(sample_rate: f64) -> Self {
        let images = images();
        let ears = [0, 1].map(|ear| Ear {
            groups: std::array::from_fn(|group| {
                images
                    .iter()
                    .filter(|image| image.group == group)
                    .map(|image| Tap {
                        stack: image.stack,
                        delay: frames(image.delay_ms[ear], sample_rate),
                        gain: image.gain[ear] as f32,
                    })
                    .collect()
            }),
            states: [0.0; GROUPS],
            diffusion: DIFFUSION_MS[ear]
                .map(|ms| Allpass::new(frames(ms, sample_rate), DIFFUSION_GAIN)),
        });
        let longest = ears
            .iter()
            .flat_map(|ear| ear.groups.iter().flatten())
            .map(|tap| tap.delay)
            .max()
            .unwrap_or(0);
        let size = (longest + 1).next_power_of_two();
        Self {
            history: [vec![0.0; size].into(), vec![0.0; size].into()],
            mask: size - 1,
            write: 0,
            damping: DAMPING_HZ.map(|hz| pole_hz(hz, sample_rate)),
            ears,
        }
    }

    pub fn process(&mut self, send: [&[f32]; 2], wet: [&mut [f32]; 2]) {
        let [wet_left, wet_right] = wet;
        let inputs = send[0].iter().zip(send[1]);
        let outputs = wet_left.iter_mut().zip(wet_right.iter_mut());
        for ((in_left, in_right), (out_left, out_right)) in inputs.zip(outputs) {
            self.history[0][self.write] = *in_left;
            self.history[1][self.write] = *in_right;
            *out_left = self.ear(0) as f32;
            *out_right = self.ear(1) as f32;
            self.write = (self.write + 1) & self.mask;
        }
    }

    #[inline(always)]
    fn ear(&mut self, index: usize) -> f64 {
        let ear = &mut self.ears[index];
        let mut output = 0.0;
        for (group, taps) in ear.groups.iter().enumerate() {
            let mut sum = 0.0;
            for tap in taps {
                let position = self.write.wrapping_sub(tap.delay) & self.mask;
                sum += f64::from(self.history[tap.stack][position]) * f64::from(tap.gain);
            }
            ear.states[group] += (sum - ear.states[group]) * self.damping[group];
            output += ear.states[group];
        }
        for allpass in &mut ear.diffusion {
            output = allpass.process(output);
        }
        output
    }
}

fn images() -> Vec<Image> {
    let mut all = Vec::new();
    for (stack, position) in STACKS.iter().enumerate() {
        let direct = distance(position);
        let mut images = Vec::new();
        for x in -MAX_ORDER..=MAX_ORDER {
            for y in -MAX_ORDER..=MAX_ORDER {
                for z in -MAX_ORDER..=MAX_ORDER {
                    let order = x.abs() + y.abs() + z.abs();
                    if order == 0 || order > MAX_ORDER {
                        continue;
                    }
                    let image = [
                        mirror(position, 0, x),
                        mirror(position, 1, y),
                        mirror(position, 2, z),
                    ];
                    let path = distance(&image);
                    let delay = (path - direct) / SPEED_OF_SOUND * 1_000.0;
                    if !(MIN_DELAY_MS..=MAX_DELAY_MS).contains(&delay) {
                        continue;
                    }
                    let strength = direct / path
                        * REFLECTIVITY[0].powi(x.abs())
                        * REFLECTIVITY[1].powi(y.abs())
                        * REFLECTIVITY[2].powi(z.abs());
                    // -1 arrives from the far left, +1 from the far right.
                    let side = (image[0] - LISTENER[0]) / path;
                    let lag = side * EAR_DISTANCE_M / SPEED_OF_SOUND * 1_000.0;
                    images.push(Image {
                        stack,
                        group: (order as usize).min(GROUPS) - 1,
                        strength,
                        delay_ms: [delay + lag.max(0.0), delay + (-lag).max(0.0)],
                        gain: [
                            strength * (1.0 - EAR_SHADOW * side.max(0.0)),
                            strength * (1.0 - EAR_SHADOW * (-side).max(0.0)),
                        ],
                    });
                }
            }
        }
        images.sort_by(|a, b| b.strength.total_cmp(&a.strength));
        images.truncate(TAPS_PER_STACK);
        all.append(&mut images);
    }
    // Unit energy per ear, so the mix control is a real reflected/direct ratio.
    let energy: f64 = all
        .iter()
        .map(|image| image.gain[0].powi(2) + image.gain[1].powi(2))
        .sum::<f64>()
        / 2.0;
    let scale = 1.0 / energy.sqrt();
    for image in &mut all {
        image.gain = image.gain.map(|gain| gain * scale);
    }
    all
}

fn mirror(point: &Point, axis: usize, order: i32) -> f64 {
    let size = ROOM[axis];
    if order % 2 == 0 {
        f64::from(order) * size + point[axis]
    } else {
        f64::from(order + 1) * size - point[axis]
    }
}

fn distance(point: &Point) -> f64 {
    (0..3)
        .map(|axis| (point[axis] - LISTENER[axis]).powi(2))
        .sum::<f64>()
        .sqrt()
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;

    fn energy(samples: &[f32], from_ms: usize, to_ms: usize) -> f64 {
        samples[from_ms * SR / 1_000..to_ms * SR / 1_000]
            .iter()
            .map(|s| f64::from(*s).powi(2))
            .sum()
    }

    #[test]
    fn arrive_after_the_direct_sound_and_differ_between_ears() {
        let frames = SR / 5;
        let mut send = vec![0.0f32; frames];
        send[0] = 1.0;
        let silence = vec![0.0f32; frames];
        let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
        EarlyReflections::new(SR as f64).process([&send, &silence], [&mut left, &mut right]);
        assert_eq!(energy(&left, 0, 5), 0.0);
        assert!(energy(&left, 6, 40) > 0.05);
        assert!(energy(&left, 65, 100) > 0.005, "rear-wall slap");
        assert!(energy(&left, 150, 200) < 1e-6);
        let difference: Vec<f32> = left.iter().zip(&right).map(|(l, r)| l - r).collect();
        assert!(energy(&right, 0, 200) > 0.05);
        assert!(energy(&difference, 0, 200) > energy(&left, 0, 200) * 0.5);
    }
}
