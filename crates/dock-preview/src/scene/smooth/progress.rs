use harbor_dock_core::{Motion, Spring};

#[cfg(test)]
#[path = "progress_tests.rs"]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Surface {
    Compact,
    Card,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    Media {
        target: u64,
        provider: String,
        origin: u8,
    },
    Download(u64),
    Focus(u16),
    Complete(u16),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Rail {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

impl Rail {
    pub(crate) fn compact(bounds: [f32; 4], vertical: bool) -> Self {
        let [left, _, right, bottom] = bounds;
        let inset = if vertical { 15. } else { 14. };
        Self {
            left: left + inset,
            top: bottom - if vertical { 10.5 } else { 13.5 },
            width: (right - left - 2. * inset).max(0.),
            height: 2.8,
        }
    }

    pub(crate) fn card(bounds: [f32; 4]) -> Self {
        let [left, _, right, bottom] = bounds;
        Self {
            left: left + 16.,
            top: bottom - 51.,
            width: (right - left - 32.).max(0.),
            height: 3.,
        }
    }

    pub(crate) fn width_px(self, dpi: u32) -> f32 {
        self.width * dpi.max(1) as f32 / 96.
    }

    pub(crate) fn fill(self, percent: u8, animated: Option<f32>) -> f32 {
        animated.unwrap_or(self.width * f32::from(percent.min(100)) / 100.).clamp(0., self.width)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Progress {
    key: Option<(Surface, Source)>,
    motion: Spring,
    target_px: f32,
    width_px: f32,
    immediate: bool,
}

impl Default for Progress {
    fn default() -> Self {
        Self {
            key: None,
            motion: Spring::at(0.),
            target_px: 0.,
            width_px: 0.,
            immediate: false,
        }
    }
}

impl Progress {
    pub(crate) fn retarget(
        &mut self,
        key: Option<(Surface, Source)>,
        percent: Option<u8>,
        width_px: f32,
        reduced: bool,
        high_contrast: bool,
    ) -> bool {
        let Some(percent) = percent.filter(|_| key.is_some()) else {
            *self = Self::default();
            return false;
        };
        if !width_px.is_finite() || width_px <= 0. {
            *self = Self::default();
            return false;
        }
        self.target_px = width_px * f32::from(percent.min(100)) / 100.;
        self.width_px = width_px;
        self.immediate = reduced || high_contrast;
        if self.key != key || self.immediate {
            self.motion = Spring::at(self.target_px);
        } else {
            self.project();
        }
        self.key = key;
        self.moving()
    }

    pub(crate) fn step(&mut self, elapsed: f32, reduced: bool) -> bool {
        if self.key.is_none() {
            return false;
        }
        if reduced || self.immediate {
            self.motion = Spring::at(self.target_px);
        } else if elapsed.is_finite() && elapsed > 0. {
            self.motion
                .step(self.target_px, elapsed.min(0.05), Motion::Slide, false);
            self.project();
        }
        self.moving()
    }

    pub(crate) fn value_dip(&self, dpi: u32) -> Option<f32> {
        self.key
            .as_ref()
            .map(|_| self.motion.value * 96. / dpi.max(1) as f32)
    }

    #[cfg(feature = "content-qa")]
    pub(crate) fn sample_px(&self) -> Option<(f32, f32)> {
        self.key.as_ref().map(|_| (self.motion.value, self.target_px))
    }

    fn moving(&self) -> bool {
        self.key.is_some() && (self.motion.value != self.target_px || self.motion.velocity != 0.)
    }

    fn project(&mut self) {
        let value = self.motion.value.clamp(0., self.width_px);
        if value != self.motion.value
            || (value == 0. && self.motion.velocity < 0.)
            || (value == self.width_px && self.motion.velocity > 0.)
        {
            self.motion = Spring::at(value);
        }
    }
}
