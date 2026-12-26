//! Continuous damped harmonic spring physics modeled after NodeLane Island's
//! `BoxMotion` (`response = 0.42s, zeta = 0.76`) so mid-flight hover/expand
//! reversals remain velocity-continuous and free of snapping.

#[derive(Clone, Copy, Debug)]
pub(super) struct Spring {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
}

impl Spring {
    pub fn at(value: f32) -> Self {
        Self {
            value,
            velocity: 0.0,
            target: value,
        }
    }

    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
    }

    pub fn step(&mut self, dt: f32, response: f32, zeta: f32, reduced: bool) -> bool {
        if reduced {
            let moved = (self.value - self.target).abs() > 0.01;
            self.snap(self.target);
            return moved;
        }
        let dt = dt.clamp(0.001, 0.04);
        let omega = std::f32::consts::TAU / response.max(0.08);
        let disp = self.value - self.target;
        let accel = -omega * omega * disp - 2.0 * zeta * omega * self.velocity;
        self.velocity += accel * dt;
        self.value += self.velocity * dt;
        if (self.value - self.target).abs() < 0.12 && self.velocity.abs() < 0.6 {
            self.value = self.target;
            self.velocity = 0.0;
            false
        } else {
            true
        }
    }

    pub fn step_unit(&mut self, dt: f32, response: f32, zeta: f32, reduced: bool) -> bool {
        if reduced {
            let moved = (self.value - self.target).abs() > 0.001;
            self.snap(self.target);
            return moved;
        }
        let dt = dt.clamp(0.001, 0.04);
        let omega = std::f32::consts::TAU / response.max(0.08);
        let disp = self.value - self.target;
        let accel = -omega * omega * disp - 2.0 * zeta * omega * self.velocity;
        self.velocity += accel * dt;
        self.value = (self.value + self.velocity * dt).clamp(-0.08, 1.08);
        if (self.value - self.target).abs() < 0.004 && self.velocity.abs() < 0.02 {
            self.value = self.target;
            self.velocity = 0.0;
            false
        } else {
            true
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct IslandMotion {
    pub width: Spring,
    pub height: Spring,
    pub radius: Spring,
    pub expand_t: Spring,
    pub hover_t: Spring,
    pub hide_t: Spring,
    pub tab_slide: Spring,
}

impl IslandMotion {
    pub fn new(width: f32, height: f32, radius: f32) -> Self {
        Self {
            width: Spring::at(width),
            height: Spring::at(height),
            radius: Spring::at(radius),
            expand_t: Spring::at(0.0),
            hover_t: Spring::at(0.0),
            hide_t: Spring::at(0.0),
            tab_slide: Spring::at(0.0),
        }
    }

    pub fn set_targets(
        &mut self,
        width: f32,
        height: f32,
        radius: f32,
        expanded: bool,
        hovered: bool,
        hidden: bool,
    ) {
        self.width.target = width;
        self.height.target = height;
        self.radius.target = radius;
        self.expand_t.target = if expanded { 1.0 } else { 0.0 };
        self.hover_t.target = if hovered { 1.0 } else { 0.0 };
        self.hide_t.target = if hidden { 1.0 } else { 0.0 };
    }

    pub fn needs_frame(&self) -> bool {
        [
            self.width, self.height, self.radius, self.expand_t, self.hover_t, self.hide_t,
            self.tab_slide,
        ]
        .iter()
        .any(|spring| spring.value != spring.target || spring.velocity != 0.0)
    }

    pub fn snap(
        &mut self,
        width: f32,
        height: f32,
        radius: f32,
        expanded: bool,
        hovered: bool,
        hidden: bool,
    ) {
        self.width.snap(width);
        self.height.snap(height);
        self.radius.snap(radius);
        self.expand_t.snap(if expanded { 1.0 } else { 0.0 });
        self.hover_t.snap(if hovered { 1.0 } else { 0.0 });
        self.hide_t.snap(if hidden { 1.0 } else { 0.0 });
    }

    pub fn set_tab_target(&mut self, tab_idx: f32, snap: bool) {
        let clamped = tab_idx.clamp(0.0, 4.0);
        if snap {
            self.tab_slide.snap(clamped);
        } else {
            self.tab_slide.target = clamped;
        }
    }

    pub fn step(&mut self, dt: f32, reduced: bool) -> bool {
        let mut active = false;
        // NodeLane morph spring: 0.40s response, 0.78 damping for organic subtle settle
        active |= self.width.step(dt, 0.40, 0.78, reduced);
        active |= self.height.step(dt, 0.40, 0.78, reduced);
        active |= self.radius.step(dt, 0.36, 0.84, reduced);
        active |= self.expand_t.step_unit(dt, 0.32, 0.90, reduced);
        active |= self.hover_t.step_unit(dt, 0.24, 0.88, reduced);
        active |= self.hide_t.step_unit(dt, 0.34, 0.94, reduced);
        if reduced {
            let moved = (self.tab_slide.value - self.tab_slide.target).abs() > 0.002;
            self.tab_slide.snap(self.tab_slide.target);
            active |= moved;
        } else {
            let step_dt = dt.clamp(0.001, 0.04);
            let omega = std::f32::consts::TAU / 0.26;
            let disp = self.tab_slide.value - self.tab_slide.target;
            let accel = -omega * omega * disp - 2.0 * 0.82 * omega * self.tab_slide.velocity;
            self.tab_slide.velocity += accel * step_dt;
            self.tab_slide.value = (self.tab_slide.value + self.tab_slide.velocity * step_dt).clamp(-0.12, 4.12);
            if (self.tab_slide.value - self.tab_slide.target).abs() < 0.005
                && self.tab_slide.velocity.abs() < 0.025
            {
                self.tab_slide.value = self.tab_slide.target;
                self.tab_slide.velocity = 0.0;
            } else {
                active = true;
            }
        }
        active
    }
}
