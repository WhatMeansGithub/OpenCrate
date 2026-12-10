//! Speed estimators: xwax's original alpha-beta filter (`pitch.h`) and the
//! two-mode Kalman filter Mixxx added in 2.5.3 (`pitch_kalman.c`).
//!
//! Both take the carrier's phase advance per sample and estimate its rate of
//! change; the decoder turns that into a pitch.

/// Alpha-beta filter, with values xwax found by experiment.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AlphaBeta {
    dt: f64,
    x: f64,
    pub v: f64,
}

const ALPHA: f64 = 1.0 / 512.0;
const BETA: f64 = ALPHA / 256.0;

impl AlphaBeta {
    pub fn new(dt: f64) -> AlphaBeta {
        AlphaBeta { dt, x: 0.0, v: 0.0 }
    }

    /// In the last `dt` seconds the position moved by `dx`.
    #[inline]
    pub fn observe(&mut self, dx: f64) {
        let predicted_x = self.x + self.v * self.dt;
        let predicted_v = self.v;
        let residual_x = dx - predicted_x;
        self.x = predicted_x + residual_x * ALPHA;
        self.v = predicted_v + residual_x * BETA / self.dt;
        self.x -= dx; // relative to the previous position
    }
}

/// Process and measurement noise for one mode of the Kalman filter.
#[derive(Clone, Copy, Debug)]
pub(crate) struct KalmanCoeffs {
    pub q: f64,
    pub r: f64,
}

/// Constant-velocity Kalman filter that switches between a steady mode for
/// playback and a reactive one for scratching when its innovation jumps.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Kalman {
    dt: f64,
    /// Position (relative to the predicted trajectory) and velocity.
    pub xk: [f64; 2],
    p_xx: f64,
    p_xv: f64,
    p_vv: f64,
    scratch_threshold: f64,
    stable: KalmanCoeffs,
    scratch: KalmanCoeffs,
    scratching: bool,
}

impl Kalman {
    pub fn new(
        dt: f64,
        stable: KalmanCoeffs,
        scratch: KalmanCoeffs,
        scratch_threshold: f64,
    ) -> Kalman {
        Kalman {
            dt,
            xk: [0.0, 0.0],
            // Large uncertainty, so the first measurements are trusted.
            p_xx: 1e6,
            p_xv: 0.0,
            p_vv: 1e6,
            scratch_threshold,
            stable,
            scratch,
            scratching: true,
        }
    }

    /// Whether the filter is in its reactive (scratch) mode.
    pub fn scratching(&self) -> bool {
        self.scratching
    }

    #[inline]
    pub fn update(&mut self, dx: f64) {
        let dt = self.dt;
        let c = if self.scratching {
            self.scratch
        } else {
            self.stable
        };

        // Prediction with F = [1 dt; 0 1] and process noise
        // Q = q [dt^3/3 dt^2/2; dt^2/2 dt].
        let q_xx = c.q * (dt * dt * dt / 3.0);
        let q_xv = c.q * (dt * dt / 2.0);
        let q_vv = c.q * dt;
        let x_pred = [self.xk[0] + self.xk[1] * dt, self.xk[1]];

        // F P F^T + Q, written out term by term as pitch_kalman.c does
        // (P[v][x] is taken as zero there and here).
        let (f00, f01, f10, f11) = (1.0, dt, 0.0, 1.0);
        let (p00, p01, p11) = (self.p_xx, self.p_xv, self.p_vv);
        let pp_xx = f00 * (f00 * p00 + f01 * p01) + f01 * (f00 * p01 + f01 * p11) + q_xx;
        let pp_xv = f10 * (f00 * p00 + f01 * p01) + f11 * (f00 * p01 + f01 * p11) + q_xv;
        let pp_vv = f10 * (f10 * p00 + f11 * p01) + f11 * (f10 * p01 + f11 * p11) + q_vv;

        // Innovation, and the mode switch on its size.
        let y = dx - x_pred[0];
        self.scratching = y.abs() > self.scratch_threshold;
        let c = if self.scratching {
            self.scratch
        } else {
            self.stable
        };

        let s = pp_xx + c.r;
        if s == 0.0 {
            return;
        }
        let inv_s = 1.0 / s;
        let k = [pp_xx * inv_s, pp_xv * inv_s];
        let mut x_upd = [x_pred[0] + k[0] * y, x_pred[1] + k[1] * y];

        self.p_xx = (1.0 - k[0]) * pp_xx;
        self.p_xv = (1.0 - k[0]) * pp_xv;
        self.p_vv = pp_vv - k[1] * pp_xv;

        // Same relative-position convention as the alpha-beta filter.
        x_upd[0] -= dx;
        self.xk = x_upd;
    }
}
