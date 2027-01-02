use super::super::contrast::{
    minimum_contrast, resolve, BackgroundBounds, Foreground, Layer, Resolution,
};
use std::cell::RefCell;

const CACHE_CAPACITY: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Request {
    pub plate: Layer,
    pub foregrounds: [Foreground; 2],
}

#[derive(Clone, Copy)]
struct Entry {
    background: BackgroundBounds,
    request: Request,
    resolution: Resolution<2>,
}

struct Cache {
    entries: [Option<Entry>; CACHE_CAPACITY],
    next: usize,
    #[cfg(test)]
    misses: usize,
}

impl Default for Cache {
    fn default() -> Self {
        Self {
            entries: [None; CACHE_CAPACITY],
            next: 0,
            #[cfg(test)]
            misses: 0,
        }
    }
}

impl Cache {
    fn get(&mut self, background: BackgroundBounds, request: Request) -> Resolution<2> {
        if let Some(entry) = self.entries.iter().flatten().find(|entry| {
            entry.background == background && entry.request == request
        }) {
            return entry.resolution;
        }
        let resolution = rendered_resolution(background, request);
        self.entries[self.next] = Some(Entry { background, request, resolution });
        self.next = (self.next + 1) % CACHE_CAPACITY;
        #[cfg(test)]
        {
            self.misses += 1;
        }
        resolution
    }
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
}

pub(super) fn cached(background: BackgroundBounds, request: Request) -> Resolution<2> {
    CACHE.with(|cache| cache.borrow_mut().get(background, request))
}

fn rendered_resolution(background: BackgroundBounds, request: Request) -> Resolution<2> {
    let mut plate = request.plate;
    loop {
        let mut resolution = resolve(background, plate, request.foregrounds);
        let rendered = background.over_opacity(resolution.plate.rgb, resolution.plate.opacity());
        let ratios = resolution.foregrounds.map(|foreground| minimum_contrast(foreground, rendered));
        if ratios.iter().zip(request.foregrounds).all(|(ratio, foreground)| {
            *ratio >= foreground.role.minimum_ratio()
        }) {
            resolution.background = rendered;
            resolution.minimum_ratios = ratios;
            return resolution;
        }
        plate = Layer {
            rgb: resolution.plate.rgb,
            alpha: resolution.plate.alpha.checked_add(1).expect("opaque neutral plates pass"),
        };
    }
}

pub(super) fn wash(background: BackgroundBounds, rgb: u32, opacity: f32) -> BackgroundBounds {
    background.union(background.over_opacity(rgb, opacity))
}

pub(super) fn opacity_range(
    background: BackgroundBounds,
    rgb: u32,
    first: f32,
    second: f32,
) -> BackgroundBounds {
    background.over_opacity(rgb, first).union(background.over_opacity(rgb, second))
}

pub(super) fn inside_rounded(
    content: [f32; 4],
    shape: [f32; 4],
    radius: f32,
    margin: f32,
) -> bool {
    if content.into_iter().chain(shape).chain([radius, margin]).any(|value| !value.is_finite())
        || content[2] <= content[0]
        || content[3] <= content[1]
        || shape[2] <= shape[0]
        || shape[3] <= shape[1]
        || margin < 0.
    {
        return false;
    }
    let radius = f64::from(radius.max(0.).min((shape[2] - shape[0]).min(shape[3] - shape[1]) * 0.5));
    let [left, top, right, bottom] = shape.map(f64::from);
    let margin = f64::from(margin);
    let [start, upper, end, lower] = content.map(f64::from);
    [start - margin, end + margin].into_iter().all(|horizontal| {
        [upper - margin, lower + margin].into_iter().all(|vertical| {
            horizontal >= left && horizontal <= right && vertical >= top && vertical <= bottom
                && (horizontal - horizontal.clamp(left + radius, right - radius)).hypot(
                    vertical - vertical.clamp(top + radius, bottom - radius),
                ) <= radius
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::super::contrast::Role;

    fn request(base: u32, text: u32, accent: u32, high_contrast: bool) -> Request {
        let role = if high_contrast { Role::HighContrastText } else { Role::Text };
        Request {
            plate: Layer { rgb: base, alpha: if high_contrast { 255 } else { 0 } },
            foregrounds: [
                Foreground { preferred: text, alternative: text, role },
                Foreground { preferred: accent, alternative: text, role: Role::KeyIcon },
            ],
        }
    }

    #[test]
    fn repeated_frames_only_lookup_the_fixed_size_cache() {
        let mut cache = Cache::default();
        let background = BackgroundBounds::UNKNOWN.over_opacity(0xe0f2ff, 0.52);
        let wanted = request(0xe0f2ff, 0x17354b, 0x235b83, false);
        let expected = cache.get(background, wanted);
        for _frame in 0..10_000 {
            assert_eq!(cache.get(background, wanted), expected);
        }
        assert_eq!(cache.misses, 1);
        assert_eq!(cache.entries.len(), CACHE_CAPACITY);
    }

    #[test]
    fn cache_identity_includes_system_colors_bounds_and_roles() {
        let mut cache = Cache::default();
        let original = request(0x000080, 0xffffff, 0xffff00, true);
        let background = BackgroundBounds::solid(0x000080);
        cache.get(background, original);
        for changed in [
            Request { plate: Layer { rgb: 0, ..original.plate }, ..original },
            Request { plate: Layer { alpha: 0, ..original.plate }, ..original },
            request(0x000080, 0xffff00, 0xffff00, true),
            request(0x000080, 0xffffff, 0x00ffff, true),
            Request {
                foregrounds: [original.foregrounds[0], Foreground {
                    role: Role::HighContrastText,
                    ..original.foregrounds[1]
                }],
                ..original
            },
        ] {
            cache.get(background, changed);
        }
        cache.get(BackgroundBounds::UNKNOWN, original);
        assert_eq!(cache.misses, 7);
    }

    #[test]
    fn animation_envelope_is_independent_of_phase_and_optional_coverage() {
        let base = BackgroundBounds::UNKNOWN.over_opacity(0x121520, 0.97);
        let envelope = opacity_range(base, 0x8fe5ce, 0.06, 0.16);
        let [lower, upper] = envelope.extrema();
        for step in 0..=1000 {
            let phase = step as f32 / 1000.;
            let actual = base.over_opacity(0x8fe5ce, 0.16 - 0.1 * phase);
            let [actual_lower, actual_upper] = actual.extrema();
            for shift in [0, 8, 16] {
                assert!((actual_lower >> shift) & 255 >= (lower >> shift) & 255);
                assert!((actual_upper >> shift) & 255 <= (upper >> shift) & 255);
            }
        }
        let optional = wash(base, 0x8fe5ce, 0.31);
        assert_eq!(optional.union(base), optional);
    }

    #[test]
    fn system_window_and_text_are_preserved_before_neutral_fallback() {
        let wanted = request(0x000080, 0xffffff, 0xffff00, true);
        let resolution = cached(BackgroundBounds::UNKNOWN, wanted);
        assert_eq!(resolution.plate, wanted.plate);
        assert_eq!(resolution.foregrounds, [0xffffff, 0xffff00]);
        assert!(resolution.minimum_ratios[0] >= 7.);
        let middle = cached(BackgroundBounds::UNKNOWN, request(0x777777, 0xffffff, 0xffffff, true));
        assert!(middle.neutral_fallback);
        assert!(middle.minimum_ratios[0] >= 7.);
    }

    #[test]
    fn every_certified_ratio_includes_the_float_rendering_envelope() {
        for base in [0x121520, 0x281b49, 0xe0f2ff, 0x777777, 0, 0xffffff] {
            for opacity in [0.52, 0.79, 0.91, 1.] {
                let outside = BackgroundBounds::UNKNOWN.over_opacity(base, opacity);
                for background in [
                    outside,
                    wash(outside, 0x8fe5ce, 0.30),
                    wash(outside, 0x0f172a, 0.14),
                    opacity_range(outside.over_opacity(base, 0.97), 0x8fe5ce, 0.06, 0.16),
                ] {
                    for high_contrast in [false, true] {
                        let wanted = request(base, 0xf6f8ff, 0x8fe5ce, high_contrast);
                        let resolution = cached(background, wanted);
                        let rendered = background.over_opacity(resolution.plate.rgb, resolution.plate.opacity());
                        assert_eq!(resolution.background, rendered);
                        for (index, foreground) in wanted.foregrounds.into_iter().enumerate() {
                            assert!(resolution.minimum_ratios[index] >= foreground.role.minimum_ratio());
                            assert_eq!(resolution.minimum_ratios[index], minimum_contrast(resolution.foregrounds[index], rendered));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn resource_accent_text_uses_the_text_threshold() {
        let background = BackgroundBounds::solid(0);
        let mut wanted = request(0, 0xffffff, 0x666666, false);
        assert_eq!(cached(background, wanted).foregrounds[1], 0x666666);
        wanted.foregrounds[1].role = Role::Text;
        assert_eq!(cached(background, wanted).foregrounds[1], 0xffffff);
        wanted.foregrounds[1].role = Role::HighContrastText;
        assert!(cached(background, wanted).minimum_ratios[1] >= 7.);
    }

    #[test]
    fn rotated_shapes_have_the_same_complete_coverage_decision() {
        let shape = [2., 2., 158., 46.];
        let content = [40., 12., 120., 36.];
        assert!(inside_rounded(content, shape, 22., 3.));
        let rotate = |[left, top, right, bottom]: [f32; 4]| [-bottom, left, -top, right];
        assert!(inside_rounded(rotate(content), rotate(shape), 22., 3.));
        assert!(!inside_rounded([3., 3., 12., 12.], shape, 22., 3.));
        assert!(!inside_rounded(content, shape, 22., -1.));
        assert!(!inside_rounded([f32::NAN, 1., 2., 3.], shape, 22., 3.));
    }
}
