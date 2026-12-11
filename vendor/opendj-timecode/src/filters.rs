//! The small filters the decoder runs on every sample (Mixxx's
//! `lib/xwax/filters.c`, `ringbuffer.c` and the matrix maths of `fmatrix.c`
//! that sizes the Savitzky-Golay filter).
//!
//! They work on 32-bit integer samples and round and truncate exactly where
//! the C code does, so the port decodes the same as Mixxx. Everything is
//! allocated when a filter is made; nothing allocates per sample.

use std::f64::consts::PI;

/// A short delay line: index 0 is the newest sample, 1 the one before, and
/// so on (xwax's `ringbuffer`).
#[derive(Clone, Debug)]
pub(crate) struct Ring {
    data: Box<[i32]>,
    current: usize,
}

impl Ring {
    pub fn new(size: usize) -> Ring {
        Ring {
            data: vec![0; size].into_boxed_slice(),
            current: size - 1,
        }
    }

    #[inline]
    pub fn push(&mut self, x: i32) {
        self.current = if self.current == 0 {
            self.data.len() - 1
        } else {
            self.current - 1
        };
        self.data[self.current] = x;
    }

    #[inline]
    pub fn at(&self, i: usize) -> i32 {
        self.data[(self.current + i) % self.data.len()]
    }
}

/// Exponentially weighted moving average. The state is an integer, as in
/// xwax, so it truncates on every step.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ewma {
    alpha: f64,
    y_old: i32,
}

impl Ewma {
    pub fn new(alpha: f64) -> Ewma {
        Ewma { alpha, y_old: 0 }
    }

    /// A time constant of `k` carrier cycles.
    pub fn adaptive(k: f64, f_carrier: f64, fs: f64) -> Ewma {
        let tau = k / f_carrier;
        Ewma::new(1.0 - (-1.0 / (fs * tau)).exp())
    }

    #[inline]
    pub fn process(&mut self, x: i32) -> i32 {
        let y = (self.alpha * x as f64 + (1.0 - self.alpha) * self.y_old as f64) as i32;
        self.y_old = y;
        y
    }
}

/// Difference from the previous sample, without gain compensation.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Differentiator {
    x_old: i32,
}

impl Differentiator {
    #[inline]
    pub fn process(&mut self, x: i32) -> i32 {
        let y = x.wrapping_sub(self.x_old);
        self.x_old = x;
        y
    }
}

/// Running root mean square.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Rms {
    alpha: f64,
    squared_old: f64,
}

impl Rms {
    /// xwax passes `alpha` as a C `float`, so it is rounded to single
    /// precision here too.
    pub fn new(alpha: f32) -> Rms {
        Rms {
            alpha: alpha as f64,
            squared_old: 0.0,
        }
    }

    #[inline]
    pub fn process(&mut self, x: i32) -> i32 {
        let squared = x as f64 * x as f64;
        self.squared_old = (1.0 - self.alpha) * self.squared_old + self.alpha * squared;
        self.squared_old.sqrt().round() as i32
    }
}

/// First-order high pass that takes out turntable rumble.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Rumble {
    alpha: f64,
    x_old: f64,
    y_old: f64,
}

impl Rumble {
    pub fn new(fs: u32, fc: f64) -> Rumble {
        let rc = 1.0 / (2.0 * PI * fc);
        let dt = 1.0 / fs as f64;
        Rumble {
            alpha: rc / (rc + dt),
            x_old: 0.0,
            y_old: 0.0,
        }
    }

    #[inline]
    pub fn process(&mut self, x: i32) -> i32 {
        let y = self.alpha * (self.y_old + x as f64 - self.x_old);
        self.x_old = x as f64;
        self.y_old = y;
        y.round() as i32
    }
}

pub(crate) const SAVGOL_MAX_WINDOW_SIZE: usize = 255;

/// Savitzky-Golay smoothing: a least-squares polynomial fit over a window.
#[derive(Clone, Debug)]
pub(crate) struct SavGol {
    coeff: Box<[f64]>,
    delayline: Ring,
}

impl SavGol {
    pub fn new(window_size: usize, polyorder: usize) -> SavGol {
        let coeff = savgol_coeffs(window_size, polyorder)
            .expect("Savitzky-Golay window must be odd and larger than the order");
        SavGol {
            coeff: coeff.into_boxed_slice(),
            delayline: Ring::new(window_size),
        }
    }

    #[inline]
    pub fn process(&mut self, x: i32) -> i32 {
        self.delayline.push(x);
        let mut y = 0.0;
        for (i, c) in self.coeff.iter().enumerate() {
            y += c * self.delayline.at(i) as f64;
        }
        y.clamp(i32::MIN as f64, i32::MAX as f64).round() as i32
    }
}

/// The largest window of a Savitzky-Golay filter of this order that still
/// passes `cutoff` (cycles per sample) within -3 dB.
pub(crate) fn savgol_window_size(polyorder: usize, cutoff: f64) -> usize {
    let mut min = (polyorder + 1).max(3);
    if min.is_multiple_of(2) {
        min += 1;
    }
    if cutoff >= 0.5 {
        return min;
    }
    let mut best = min;
    let mut n = min;
    while n <= SAVGOL_MAX_WINDOW_SIZE {
        let Some(coeff) = savgol_coeffs(n, polyorder) else {
            break;
        };
        if savgol_gain(&coeff, cutoff) < std::f64::consts::FRAC_1_SQRT_2 {
            break;
        }
        best = n;
        n += 2;
    }
    best
}

/// Magnitude of the filter's response at `f` cycles per sample.
fn savgol_gain(coeff: &[f64], f: f64) -> f64 {
    let m = (coeff.len() as i64 - 1) / 2;
    let (mut re, mut im) = (0.0, 0.0);
    for (i, c) in coeff.iter().enumerate() {
        let k = i as i64 - m;
        re += c * (2.0 * PI * f * k as f64).cos();
        im -= c * (2.0 * PI * f * k as f64).sin();
    }
    (re * re + im * im).sqrt()
}

/// Row-major dense matrix, as in `fmatrix.c`.
struct Mat {
    rows: usize,
    cols: usize,
    data: Vec<f64>,
}

impl Mat {
    fn new(rows: usize, cols: usize) -> Mat {
        Mat {
            rows,
            cols,
            data: vec![0.0; rows * cols],
        }
    }
    fn get(&self, r: usize, c: usize) -> f64 {
        self.data[r * self.cols + c]
    }
    fn set(&mut self, r: usize, c: usize, v: f64) {
        self.data[r * self.cols + c] = v;
    }
    fn trans(&self) -> Mat {
        let mut t = Mat::new(self.cols, self.rows);
        for i in 0..self.rows {
            for j in 0..self.cols {
                t.set(j, i, self.get(i, j));
            }
        }
        t
    }
    fn mul(&self, b: &Mat) -> Mat {
        let mut d = Mat::new(self.rows, b.cols);
        for i in 0..self.rows {
            for j in 0..b.cols {
                let mut sum = 0.0;
                for k in 0..self.cols {
                    sum += self.get(i, k) * b.get(k, j);
                }
                d.set(i, j, sum);
            }
        }
        d
    }

    /// Inverse by LUP decomposition with partial pivoting, the way
    /// `fmat_inv` does it for matrices of 4 x 4 and larger. The loops index
    /// as the C code does, so the sums round the same way.
    #[allow(clippy::needless_range_loop)]
    fn inv(&self) -> Option<Mat> {
        let n = self.rows;
        if n < 4 {
            return self.inv_small();
        }
        let mut lu = Mat {
            rows: n,
            cols: n,
            data: self.data.clone(),
        };
        let a = &mut lu.data;
        let mut perm: Vec<usize> = (0..n).collect();
        for k in 0..n {
            let mut pivot_row = k;
            let mut max_abs = a[k * n + k].abs();
            for i in k + 1..n {
                let v = a[i * n + k].abs();
                if v > max_abs {
                    max_abs = v;
                    pivot_row = i;
                }
            }
            if max_abs < 1e-12 {
                return None;
            }
            if pivot_row != k {
                for j in 0..n {
                    a.swap(k * n + j, pivot_row * n + j);
                }
                perm.swap(k, pivot_row);
            }
            let pivot = a[k * n + k];
            for i in k + 1..n {
                a[i * n + k] /= pivot;
                let lik = a[i * n + k];
                for j in k + 1..n {
                    a[i * n + j] -= lik * a[k * n + j];
                }
            }
        }
        let mut dest = Mat::new(n, n);
        let mut x = vec![0.0; n];
        for col in 0..n {
            for i in 0..n {
                let mut sum = if perm[i] == col { 1.0 } else { 0.0 };
                for j in 0..i {
                    sum -= lu.data[i * n + j] * x[j];
                }
                x[i] = sum;
            }
            for i in (0..n).rev() {
                let mut sum = x[i];
                for j in i + 1..n {
                    sum -= lu.data[i * n + j] * x[j];
                }
                x[i] = sum / lu.data[i * n + i];
            }
            for (row, v) in x.iter().enumerate() {
                dest.set(row, col, *v);
            }
        }
        Some(dest)
    }

    /// `fmat_inv`'s closed forms for 1 x 1 to 3 x 3.
    fn inv_small(&self) -> Option<Mat> {
        let m = &self.data;
        let mut d = Mat::new(self.rows, self.rows);
        match self.rows {
            1 => {
                if m[0].abs() < 1e-12 {
                    return None;
                }
                d.data[0] = 1.0 / m[0];
            }
            2 => {
                let det = m[0] * m[3] - m[1] * m[2];
                if det.abs() < 1e-12 {
                    return None;
                }
                let inv = 1.0 / det;
                d.data = vec![m[3] * inv, -m[1] * inv, -m[2] * inv, m[0] * inv];
            }
            3 => {
                let (a, b, c, dd, e, f, g, h, i) =
                    (m[0], m[1], m[2], m[3], m[4], m[5], m[6], m[7], m[8]);
                let ca = e * i - f * h;
                let cb = -(dd * i - f * g);
                let cc = dd * h - e * g;
                let cd = -(b * i - c * h);
                let ce = a * i - c * g;
                let cf = -(a * h - b * g);
                let cg = b * f - c * e;
                let ch = -(a * f - c * dd);
                let ci = a * e - b * dd;
                let det = a * ca + b * cb + c * cc;
                if det.abs() < 1e-12 {
                    return None;
                }
                let inv = 1.0 / det;
                d.data = [ca, cd, cg, cb, ce, ch, cc, cf, ci]
                    .iter()
                    .map(|v| v * inv)
                    .collect();
            }
            _ => return None,
        }
        Some(d)
    }
}

/// Savitzky-Golay coefficients from the Vandermonde matrix, normalised to
/// unity gain at DC.
fn savgol_coeffs(window_size: usize, polyorder: usize) -> Option<Vec<f64>> {
    if window_size.is_multiple_of(2) || polyorder >= window_size {
        return None;
    }
    let m = (window_size - 1) / 2;
    let cols = polyorder + 1;
    let mut a = Mat::new(window_size, cols);
    for n in 0..window_size {
        let base = n as i64 - m as i64;
        for i in 0..cols {
            a.set(n, i, (base as f64).powf(i as f64));
        }
    }
    let at = a.trans();
    let b = at.mul(&a);
    let h = b.inv()?.mul(&at);
    let mut coeff: Vec<f64> = (0..window_size).map(|i| h.get(0, i)).collect();
    let sum: f64 = coeff.iter().sum();
    for c in &mut coeff {
        *c /= sum;
    }
    Some(coeff)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_reads_newest_first() {
        let mut r = Ring::new(3);
        for x in 1..=4 {
            r.push(x);
        }
        assert_eq!((r.at(0), r.at(1), r.at(2)), (4, 3, 2));
    }

    #[test]
    fn savgol_keeps_a_straight_line() {
        let mut f = SavGol::new(7, 3);
        let mut y = 0;
        for x in 0..50 {
            y = f.process(x * 1000);
        }
        // The output lags by the half width of the window.
        assert_eq!(y, (49 - 3) * 1000);
    }

    #[test]
    fn savgol_window_shrinks_as_the_cutoff_rises() {
        let low = savgol_window_size(3, 0.02);
        let high = savgol_window_size(3, 0.2);
        assert!(low > high, "{low} vs {high}");
        assert_eq!(savgol_window_size(3, 0.6), 5);
    }
}
