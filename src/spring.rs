/// Damped harmonic spring solver for fluid Dynamic Island-style pill motion.
#[derive(Debug, Clone)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
    pub stiffness: f32,
    pub damping: f32,
}

impl Spring {
    pub fn new(initial: f32, stiffness: f32, damping: f32) -> Self {
        Self {
            value: initial,
            velocity: 0.0,
            target: initial,
            stiffness,
            damping,
        }
    }

    pub fn set_target(&mut self, target: f32) {
        self.target = target;
    }

    /// Semi-implicit Euler sub-stepped integration for rock-solid stability across 60Hz–240Hz.
    pub fn step(&mut self, dt: f32) {
        let clamped_dt = dt.clamp(0.001, 0.05);
        let substeps = 4;
        let sub_dt = clamped_dt / (substeps as f32);

        for _ in 0..substeps {
            let displacement = self.value - self.target;
            let force = -self.stiffness * displacement - self.damping * self.velocity;
            self.velocity += force * sub_dt;
            self.value += self.velocity * sub_dt;
        }

        if self.is_settled() {
            self.value = self.target;
            self.velocity = 0.0;
        }
    }

    pub fn is_settled(&self) -> bool {
        (self.value - self.target).abs() < 0.0015 && self.velocity.abs() < 0.004
    }
}

/// All animated UI channels for the floating pill.
pub struct PillAnimator {
    /// 0.0 = FN OFF, 1.0 = FN ON (expressive under-damped spring with subtle Dynamic Island bounce)
    pub active: Spring,
    /// 0.0 = resting, 1.0 = hovered (crisp, critically damped)
    pub hover: Spring,
    /// 0.0 = idle, 1.0 = pressed/dragging (subtle tactile scale press)
    pub press: Spring,
    /// 0.0..1.0 one-shot ripple pulse triggered when FN flips ON
    pub pulse: f32,
    pub pulse_running: bool,
}

impl PillAnimator {
    pub fn new(initial_active: bool) -> Self {
        let v = if initial_active { 1.0 } else { 0.0 };
        Self {
            active: Spring::new(v, 360.0, 26.0),
            hover: Spring::new(0.0, 420.0, 36.0),
            press: Spring::new(0.0, 520.0, 38.0),
            pulse: 0.0,
            pulse_running: false,
        }
    }

    pub fn set_active(&mut self, active: bool) {
        let target = if active { 1.0 } else { 0.0 };
        if (self.active.target - target).abs() > 0.1 {
            self.active.set_target(target);
            if active {
                self.pulse = 0.0;
                self.pulse_running = true;
            }
        }
    }

    pub fn set_hover(&mut self, hovered: bool) {
        self.hover.set_target(if hovered { 1.0 } else { 0.0 });
    }

    pub fn set_press(&mut self, pressed: bool) {
        self.press.set_target(if pressed { 1.0 } else { 0.0 });
    }

    pub fn step(&mut self, dt: f32) {
        self.active.step(dt);
        self.hover.step(dt);
        self.press.step(dt);
        if self.pulse_running {
            self.pulse += dt * 2.1;
            if self.pulse >= 1.0 {
                self.pulse = 1.0;
                self.pulse_running = false;
            }
        }
    }

    pub fn is_settled(&self) -> bool {
        self.active.is_settled()
            && self.hover.is_settled()
            && self.press.is_settled()
            && !self.pulse_running
    }
}
