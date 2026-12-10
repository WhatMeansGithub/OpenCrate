//! The master limiter: turns the mix down just before a peak that would go
//! past full scale, instead of letting it clip.
//!
//! It looks 1.5 ms ahead (the sound is delayed by that much), so the level
//! is already down when the peak arrives, and lets it come back slowly.

/// How far ahead it looks.
const LOOKAHEAD_SECONDS: f32 = 0.0015;
/// Time constant of the level coming back up after a peak.
const RELEASE_SECONDS: f32 = 0.15;
/// Peaks are held at full scale.
const CEILING: f32 = 1.0;

/// Stereo limiter. All memory is allocated up front, so `process` is safe on
/// the audio thread.
pub struct Limiter {
    /// The delayed sound.
    delay: Vec<[f32; 2]>,
    /// The gain each frame in the window needs.
    needed: Vec<f32>,
    /// Recent held gains, averaged so the gain moves smoothly.
    smooth: Vec<f32>,
    pos: usize,
    held: f32,
    release: f32,
}

impl Limiter {
    pub fn new(rate: f32) -> Self {
        let window = ((LOOKAHEAD_SECONDS * rate) as usize).max(2);
        Limiter {
            delay: vec![[0.0; 2]; window],
            needed: vec![1.0; window],
            smooth: vec![1.0; window],
            pos: 0,
            held: 1.0,
            release: 1.0 - (-1.0 / (RELEASE_SECONDS * rate)).exp(),
        }
    }

    /// Forget what's in the delay (when switched off).
    pub fn reset(&mut self) {
        self.delay.fill([0.0; 2]);
        self.needed.fill(1.0);
        self.smooth.fill(1.0);
        self.held = 1.0;
    }

    /// Limit interleaved stereo in place.
    pub fn process(&mut self, buf: &mut [f32]) {
        let window = self.delay.len();
        for frame in buf.as_chunks_mut::<2>().0 {
            let level = frame[0].abs().max(frame[1].abs());
            self.delay[self.pos] = *frame;
            self.needed[self.pos] = if level > CEILING {
                CEILING / level
            } else {
                1.0
            };
            // Down at once to what any frame in the window needs, up slowly.
            let floor = self.needed.iter().copied().fold(1.0, f32::min);
            self.held = floor.min(self.held + (1.0 - self.held) * self.release);
            self.smooth[self.pos] = self.held;
            let gain = self.smooth.iter().sum::<f32>() / window as f32;
            self.pos = (self.pos + 1) % window;
            // The oldest frame in the delay.
            let out = self.delay[self.pos];
            *frame = [out[0] * gain, out[1] * gain];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peaks_stay_at_full_scale_and_quiet_sound_is_untouched() {
        let rate = 44_100.0;
        // Quiet, then a burst at twice full scale, then quiet again.
        let level = |i: usize| match i {
            1_000..2_000 => 2.0f32,
            _ => 0.5,
        };
        let mut buf: Vec<f32> = (0..40_000).flat_map(|i| [level(i), -level(i)]).collect();
        let mut limiter = Limiter::new(rate);
        let delay = limiter.delay.len() - 1;
        limiter.process(&mut buf);
        let out: Vec<f32> = buf.iter().step_by(2).copied().collect();
        assert!(out.iter().all(|v| *v <= CEILING + 1e-4));
        // Before the burst: only delayed.
        assert!((out[delay + 100] - 0.5).abs() < 1e-4);
        // During it: held at full scale.
        assert!((out[1_500] - 1.0).abs() < 1e-3, "{}", out[1_500]);
        // Long after: back to where it was.
        assert!((out[39_999] - 0.5).abs() < 0.01, "{}", out[39_999]);
    }
}
