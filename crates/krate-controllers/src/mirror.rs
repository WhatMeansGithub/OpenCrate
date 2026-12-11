//! A control that both the controller and the app write.

use opendj_control::ControlHandle;

/// How far apart two values may be and still be the same one (the app keeps
/// some as `f32`).
const SAME: f64 = 1e-6;

/// A control with the value last seen in it, which tells the controller's
/// writes from the app's.
pub struct Mirror {
    pub handle: ControlHandle,
    seen: f64,
}

impl Mirror {
    pub fn new(handle: ControlHandle) -> Mirror {
        let seen = handle.get();
        Mirror { handle, seen }
    }

    /// The new value, if the controller changed it.
    pub fn changed(&mut self) -> Option<f64> {
        let value = self.handle.get();
        (value != self.seen).then(|| {
            self.seen = value;
            value
        })
    }

    /// Show the app's value, unless a change from the controller is still
    /// waiting to be read.
    pub fn show(&mut self, value: f64) {
        if self.handle.get() == self.seen && (value - self.seen).abs() > SAME {
            self.handle.set(value);
            self.seen = self.handle.get();
        }
    }

    pub fn show_bool(&mut self, on: bool) {
        self.show(if on { 1.0 } else { 0.0 });
    }

    /// Where a knob at `position` (0..1) puts this control.
    pub fn value_at(&self, position: f64) -> f64 {
        let (min, max) = self.handle.range();
        let default = self.handle.default_value();
        let p = position.clamp(0.0, 1.0);
        match self.handle.behavior() {
            opendj_control::Behavior::CenteredOnDefault if p <= 0.5 => {
                min + (default - min) * p * 2.0
            }
            opendj_control::Behavior::CenteredOnDefault => {
                default + (max - default) * (p - 0.5) * 2.0
            }
            _ => min + (max - min) * p,
        }
    }
}

/// A momentary button.
pub struct Button {
    handle: ControlHandle,
    version: u32,
    held: bool,
}

impl Button {
    pub fn new(handle: ControlHandle) -> Button {
        let version = handle.version();
        Button {
            handle,
            version,
            held: false,
        }
    }

    /// The presses (`true`) and releases since the last call, also a tap
    /// that began and ended in between.
    pub fn events(&mut self) -> &'static [bool] {
        let version = self.handle.version();
        if version == self.version {
            return &[];
        }
        let changes = version.wrapping_sub(self.version);
        self.version = version;
        let down = self.handle.get_bool();
        let was = std::mem::replace(&mut self.held, down);
        match (was, down) {
            (false, true) => &[true],
            (true, false) => &[false],
            (false, false) => &[true, false],
            (true, true) if changes >= 2 => &[false, true],
            (true, true) => &[],
        }
    }

    /// Let go of a held button.
    pub fn release(&mut self) -> bool {
        std::mem::take(&mut self.held)
    }
}

/// Take what a counted or relative `Free` control has gathered (presses, or
/// an encoder's steps), leaving fractions to add up.
pub fn take_steps(handle: &ControlHandle) -> i32 {
    let steps = handle.get().trunc();
    if steps != 0.0 {
        handle.set(handle.get() - steps);
    }
    steps as i32
}
