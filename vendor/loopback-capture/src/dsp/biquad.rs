use std::f64::consts::{FRAC_1_SQRT_2, SQRT_2, TAU};

#[derive(Clone, Copy)]
pub struct Coefficients {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

impl Coefficients {
    const IDENTITY: Self = Self {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
    };

    fn normalized(b: [f64; 3], a: [f64; 3]) -> Self {
        Self {
            b0: b[0] / a[0],
            b1: b[1] / a[0],
            b2: b[2] / a[0],
            a1: a[1] / a[0],
            a2: a[2] / a[0],
        }
    }

    pub fn low_shelf(rate: f64, hz: f64, gain_db: f64) -> Self {
        Self::shelf(rate, hz, gain_db, 1.0)
    }

    pub fn high_shelf(rate: f64, hz: f64, gain_db: f64) -> Self {
        Self::shelf(rate, hz, gain_db, -1.0)
    }

    /// RBJ shelf; the high shelf is the low shelf with the cosine terms negated.
    fn shelf(rate: f64, hz: f64, gain_db: f64, sign: f64) -> Self {
        let a = 10f64.powf(gain_db / 40.0);
        let w = TAU * hz / rate;
        let cos = w.cos() * sign;
        let beta = 2.0 * a.sqrt() * (w.sin() / 2.0) * SQRT_2;
        let (up, down) = (a + 1.0, a - 1.0);
        Self::normalized(
            [
                a * (up - down * cos + beta),
                2.0 * a * (down - up * cos) * sign,
                a * (up - down * cos - beta),
            ],
            [
                up + down * cos + beta,
                -2.0 * (down + up * cos) * sign,
                up + down * cos - beta,
            ],
        )
    }

    pub fn peaking(rate: f64, hz: f64, gain_db: f64, q: f64) -> Self {
        let a = 10f64.powf(gain_db / 40.0);
        let w = TAU * hz / rate;
        let alpha = w.sin() / (2.0 * q);
        let middle = -2.0 * w.cos();
        Self::normalized(
            [1.0 + alpha * a, middle, 1.0 - alpha * a],
            [1.0 + alpha / a, middle, 1.0 - alpha / a],
        )
    }

    pub fn high_pass(rate: f64, hz: f64) -> Self {
        let w = TAU * hz / rate;
        let (cos, alpha) = (w.cos(), w.sin() / (2.0 * FRAC_1_SQRT_2));
        let b = (1.0 + cos) / 2.0;
        Self::normalized([b, -2.0 * b, b], [1.0 + alpha, -2.0 * cos, 1.0 - alpha])
    }

    pub fn low_pass(rate: f64, hz: f64, q: f64) -> Self {
        let w = TAU * hz / rate;
        let (cos, alpha) = (w.cos(), w.sin() / (2.0 * q));
        let b = (1.0 - cos) / 2.0;
        Self::normalized([b, 2.0 * b, b], [1.0 + alpha, -2.0 * cos, 1.0 - alpha])
    }
}

#[derive(Clone, Copy)]
pub struct Biquad {
    coefficients: Coefficients,
    z1: f64,
    z2: f64,
}

impl Biquad {
    pub fn new(coefficients: Coefficients) -> Self {
        Self {
            coefficients,
            z1: 0.0,
            z2: 0.0,
        }
    }

    pub fn set(&mut self, coefficients: Coefficients) {
        self.coefficients = coefficients;
    }

    #[inline(always)]
    pub fn process(&mut self, input: f64) -> f64 {
        let c = &self.coefficients;
        let output = c.b0 * input + self.z1;
        self.z1 = c.b1 * input - c.a1 * output + self.z2;
        self.z2 = c.b2 * input - c.a2 * output;
        output
    }
}

pub struct StereoBiquad([Biquad; 2]);

impl StereoBiquad {
    pub fn new(coefficients: Coefficients) -> Self {
        Self([Biquad::new(coefficients); 2])
    }

    pub fn identity() -> Self {
        Self::new(Coefficients::IDENTITY)
    }

    pub fn set(&mut self, coefficients: Coefficients) {
        self.0[0].set(coefficients);
        self.0[1].set(coefficients);
    }

    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let [filter_left, filter_right] = &mut self.0;
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            *l = filter_left.process(f64::from(*l)) as f32;
            *r = filter_right.process(f64::from(*r)) as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;

    fn gain_db(coefficients: Coefficients, hz: f64) -> f64 {
        let mut filter = Biquad::new(coefficients);
        let output: Vec<f32> = sine(hz, 0.5, SR)
            .iter()
            .map(|s| filter.process(f64::from(*s)) as f32)
            .collect();
        db(level(&output[SR / 2..], hz) / 0.5)
    }

    #[test]
    fn shelves_and_peaks_reach_their_gain_on_the_right_side() {
        let rate = SR as f64;
        assert!((gain_db(Coefficients::low_shelf(rate, 200.0, 9.0), 20.0) - 9.0).abs() < 0.2);
        assert!(gain_db(Coefficients::low_shelf(rate, 200.0, 9.0), 4_000.0).abs() < 0.1);
        assert!(
            (gain_db(Coefficients::high_shelf(rate, 4_000.0, -6.0), 18_000.0) + 6.0).abs() < 0.2
        );
        assert!(gain_db(Coefficients::high_shelf(rate, 4_000.0, -6.0), 200.0).abs() < 0.1);
        assert!(
            (gain_db(Coefficients::peaking(rate, 1_000.0, 4.0, 1.0), 1_000.0) - 4.0).abs() < 0.05
        );
    }

    #[test]
    fn passes_cut_at_their_corner() {
        let rate = SR as f64;
        assert!((gain_db(Coefficients::high_pass(rate, 100.0), 100.0) + 3.0).abs() < 0.1);
        assert!((gain_db(Coefficients::low_pass(rate, 1_000.0, 0.5), 1_000.0) + 6.0).abs() < 0.1);
    }
}
