//! Platform-free drawing plan shared by the actual GDI renderer and boundary tests.
use crate::{
    appearance::{Family, Material, Profile, Style},
    format::weekday_index,
};
#[derive(Clone, Copy, Debug)]
pub struct Stamp {
    pub year: u16,
    pub month: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
}
impl Stamp {
    pub fn weekday(self) -> usize {
        weekday_index(self.year, self.month, self.day) as usize
    }
    pub fn time(self, seconds: bool, hour24: bool) -> String {
        let h = if hour24 {
            self.hour
        } else {
            (self.hour + 11) % 12 + 1
        };
        let mut t = if seconds {
            format!("{h:02}:{:02}:{:02}", self.minute, self.second)
        } else {
            format!("{h:02}:{:02}", self.minute)
        };
        if !hour24 {
            t += if self.hour < 12 { " AM" } else { " PM" }
        }
        t
    }
    pub fn date_cn(self) -> String {
        format!(
            "{}月{}日 周{}",
            self.month,
            self.day,
            ["日", "一", "二", "三", "四", "五", "六"][self.weekday()]
        )
    }
    pub fn en_day(self) -> &'static str {
        [
            "Sunday",
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
        ][self.weekday()]
    }
    pub fn en_month(self) -> &'static str {
        [
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ][(self.month.clamp(1, 12) - 1) as usize]
    }
    pub fn hour_angle(self) -> f32 {
        (self.hour % 12) as f32 * 30. + self.minute as f32 * 0.5 + self.second as f32 / 120.
    }
    pub fn minute_angle(self) -> f32 {
        self.minute as f32 * 6. + self.second as f32 * 0.1
    }
    pub fn day_fraction(self) -> f32 {
        (self.hour * 60 + self.minute) as f32 / 1440.
    }
}
#[derive(Clone, Debug)]
pub enum Primitive {
    Text {
        value: String,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        size: f32,
        face: String,
        weight: i32,
        opacity: u8,
        left: bool,
        italic: bool,
    },
    Line {
        a: (f32, f32),
        b: (f32, f32),
        width: f32,
        opacity: u8,
        red: bool,
    },
    Circle {
        center: (f32, f32),
        radius: f32,
        width: f32,
        opacity: u8,
    },
    Box {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        opacity: u8,
    },
}
struct Builder<'a> {
    v: Vec<Primitive>,
    p: &'a Profile,
}
impl Builder<'_> {
    fn text(
        &mut self,
        value: impl Into<String>,
        area: [f32; 4],
        size: f32,
        face: &str,
        weight: i32,
        opacity: u8,
        left: bool,
    ) {
        self.v.push(Primitive::Text {
            value: value.into(),
            x: area[0],
            y: area[1],
            w: area[2],
            h: area[3],
            size,
            face: if self.p.font.is_empty() {
                face.into()
            } else {
                self.p.font.clone()
            },
            weight,
            opacity,
            left,
            italic: face == "Georgia",
        });
    }
    fn line(&mut self, a: (f32, f32), b: (f32, f32), width: f32, opacity: u8, red: bool) {
        self.v.push(Primitive::Line {
            a,
            b,
            width,
            opacity,
            red,
        })
    }
    fn center(&mut self, value: impl Into<String>, y: f32, w: f32, size: f32, opacity: u8) {
        self.text(
            value,
            [0., y, w, size * 1.6],
            size,
            "Segoe UI",
            400,
            opacity,
            false,
        )
    }
    fn analog(&mut self, t: Stamp, variant: u8, gb: bool) {
        let c = 95.;
        let r = 78.;
        let at = |angle: f32, reach: f32| {
            let a = angle.to_radians();
            (c + a.sin() * reach, c - a.cos() * reach)
        };
        if gb {
            self.v.push(Primitive::Circle {
                center: (c, c),
                radius: 86.,
                width: 1.,
                opacity: 64,
            });
        }
        if variant == 10 {
            for h in 1..=12 {
                let a = (h as f32 * 30.).to_radians();
                let reach = 68. / a.sin().abs().max(a.cos().abs());
                let (x, y) = at(h as f32 * 30., reach);
                self.text(
                    h.to_string(),
                    [x - 14., y - 13., 28., 26.],
                    15.,
                    "Segoe UI",
                    600,
                    if h % 3 == 0 { 255 } else { 199 },
                    false,
                );
            }
        } else {
            for tick in 0..60 {
                let hour = tick % 5 == 0;
                if variant != 7 && !hour {
                    continue;
                }
                let inner = r - if hour {
                    if tick % 15 == 0 {
                        12.
                    } else {
                        9.
                    }
                } else {
                    4.
                };
                self.line(
                    at(tick as f32 * 6., inner),
                    at(tick as f32 * 6., r),
                    if hour { 2. } else { 1. },
                    if hour { 230 } else { 105 },
                    false,
                );
            }
            if variant == 7 {
                for h in 1..=12 {
                    let (x, y) = at(h as f32 * 30., r - 22.);
                    self.text(
                        h.to_string(),
                        [x - 13., y - 12., 26., 24.],
                        14.,
                        "Segoe UI",
                        600,
                        255,
                        false,
                    );
                }
            }
        }
        let hour = if gb {
            (t.hour % 12) as f32 * 30. + t.minute as f32 * 0.5
        } else {
            t.hour_angle()
        };
        let min = if gb {
            t.minute as f32 * 6.
        } else {
            t.minute_angle()
        };
        self.line(
            at(hour + 180., 6.),
            at(hour, 36.),
            if gb { 3. } else { 5. },
            255,
            false,
        );
        self.line(
            at(min + 180., 8.),
            at(min, 57.),
            if gb { 1.5 } else { 4. },
            255,
            false,
        );
        if !gb {
            self.line(
                at(t.second as f32 * 6. + 180., 13.),
                at(t.second as f32 * 6., 64.),
                1.5,
                255,
                true,
            );
        }
        self.v.push(Primitive::Circle {
            center: (c, c),
            radius: 3.,
            width: 3.,
            opacity: 255,
        });
    }
}
pub fn build(style: Style, p: &Profile, t: Stamp, zone: &str) -> Vec<Primitive> {
    let style = style.shown();
    let mut b = Builder { v: Vec::new(), p };
    let cn = t.date_cn();
    let en = t.en_day();
    let time = t.time(style.seconds(), p.hour24);
    let size = p.clock_size as f32;
    if style.family == Family::Lume {
        match style.slot {
            0 => {
                b.text(
                    en,
                    [0., 26., 400., 110.],
                    76.,
                    "Segoe Script",
                    400,
                    64,
                    false,
                );
                b.center(t.time(false, true), 79., 400., 43., 255);
                if p.show_date {
                    b.center(cn, 143., 400., 15., 205);
                }
            }
            1 => {
                b.text(
                    en.to_uppercase(),
                    [0., 8., 400., 70.],
                    45.,
                    "Segoe UI Light",
                    300,
                    255,
                    false,
                );
                if p.show_date {
                    b.center(
                        format!("{} {} {}", t.day, t.en_month(), t.year),
                        87.,
                        400.,
                        17.,
                        230,
                    );
                }
                b.center(format!("- {} -", t.time(false, true)), 126., 400., 27., 255);
            }
            2 => {
                b.text(
                    en,
                    [0., 24., 400., 92.],
                    65.,
                    "Segoe Script",
                    400,
                    255,
                    false,
                );
                b.center(
                    t.time(false, false).replace(' ', " | "),
                    123.,
                    400.,
                    27.,
                    255,
                );
            }
            5 => {
                if p.show_date {
                    b.center(&cn, 23., 400., 19., 240);
                }
                b.center(&time, 72., 400., 52., 255);
            }
            6 => {
                b.center(&time, 28., 400., 52., 255);
                if p.show_date {
                    b.center(
                        format!("{:04}.{:02}.{:02}", t.year, t.month, t.day),
                        121.,
                        400.,
                        25.,
                        225,
                    );
                }
            }
            7 | 9 | 10 => b.analog(t, style.slot, false),
            8 => {
                if p.show_date {
                    b.center(cn, 31., 190., 13., 185);
                }
                b.center(t.time(false, p.hour24), 78., 190., 43., 255);
            }
            11 => {
                b.text(
                    t.time(false, p.hour24),
                    [19., 30., 163., 75.],
                    40.,
                    "Segoe UI Light",
                    300,
                    255,
                    true,
                );
                b.text(
                    if zone.is_empty() {
                        "本地时间"
                    } else {
                        zone
                    },
                    [22., 111., 152., 28.],
                    14.,
                    "Segoe UI",
                    600,
                    255,
                    true,
                );
                if p.show_date {
                    b.text(cn, [22., 146., 153., 23.], 11., "Segoe UI", 400, 190, true);
                }
            }
            _ => {}
        }
    } else {
        match style.slot {
            0 => {
                b.text(
                    &time,
                    [12., 40., 376., 85.],
                    size,
                    "Segoe UI",
                    300,
                    255,
                    true,
                );
                if p.show_date {
                    b.text(cn, [14., 129., 372., 25.], 13., "Segoe UI", 400, 190, true);
                }
            }
            1 => {
                b.text(
                    en,
                    [0., 16., 400., 115.],
                    70.,
                    "Segoe Script",
                    400,
                    77,
                    false,
                );
                b.center(&time, 69., 400., size, 255);
                if p.show_date {
                    b.center(
                        format!("{:02} {}", t.day, t.en_month()),
                        146.,
                        400.,
                        13.,
                        200,
                    );
                }
            }
            2 => {
                b.text(
                    &time,
                    [0., 38., 400., 85.],
                    size,
                    "Segoe UI Light",
                    200,
                    255,
                    false,
                );
                if p.show_date {
                    b.center(cn, 135., 400., 13., 190);
                }
            }
            3 => {
                b.text(en, [12., 6., 380., 45.], 28., "Segoe UI", 600, 255, true);
                b.text(
                    &time,
                    [12., 62., 380., 85.],
                    size,
                    "Segoe UI",
                    300,
                    255,
                    true,
                );
                if p.show_date {
                    b.text(cn, [14., 151., 372., 23.], 13., "Segoe UI", 400, 190, true);
                }
            }
            4 => {
                for x in [49., 207.] {
                    b.v.push(Primitive::Box {
                        x,
                        y: 34.,
                        w: 144.,
                        h: 106.,
                        radius: 12.,
                        opacity: 35,
                    });
                }
                let hour = if p.hour24 {
                    t.hour
                } else {
                    (t.hour + 11) % 12 + 1
                };
                b.text(
                    format!("{hour:02}"),
                    [49., 36., 144., 100.],
                    size,
                    "Segoe UI",
                    300,
                    255,
                    false,
                );
                b.text(
                    format!("{:02}", t.minute),
                    [207., 36., 144., 100.],
                    size,
                    "Segoe UI",
                    300,
                    255,
                    false,
                );
                if !p.hour24 {
                    b.center(if t.hour < 12 { "AM" } else { "PM" }, 145., 400., 12., 255);
                }
                if p.show_date {
                    b.center(cn, 166., 400., 13., 190);
                }
            }
            5 => {
                b.center(
                    en.to_uppercase()
                        .chars()
                        .map(|c| c.to_string())
                        .collect::<Vec<_>>()
                        .join(" "),
                    4.,
                    400.,
                    30.,
                    255,
                );
                b.line((181., 66.), (219., 66.), 1., 115, false);
                if p.show_date {
                    b.center(
                        format!("{:02} {} {}", t.day, t.en_month(), t.year).to_uppercase(),
                        84.,
                        400.,
                        12.,
                        210,
                    );
                }
                b.center(&time, 118., 400., size * 0.68, 255);
            }
            6 | 12 => {
                let day_width = if style.slot == 6 { 125. } else { 90. };
                let left = if p.show_date { day_width + 35. } else { 0. };
                if p.show_date {
                    b.text(
                        format!("{} {}", &t.en_month()[..3].to_uppercase(), t.year),
                        [0., 29., day_width, 25.],
                        12.,
                        "Segoe UI",
                        400,
                        230,
                        false,
                    );
                    b.text(
                        format!("{:02}", t.day),
                        [0., 54., day_width, 115.],
                        if style.slot == 6 { 84. } else { 56. },
                        if style.slot == 6 {
                            "Georgia"
                        } else {
                            "Segoe UI"
                        },
                        300,
                        255,
                        false,
                    );
                    b.line((day_width + 9., 20.), (day_width + 9., 171.), 1., 90, false);
                }
                b.text(
                    en,
                    [left, 27., 400. - left, 30.],
                    if style.slot == 6 { 17. } else { 13. },
                    "Segoe UI",
                    500,
                    255,
                    true,
                );
                b.text(
                    &time,
                    [left, 67., 400. - left, 75.],
                    size * if style.slot == 6 { 0.83 } else { 0.70 },
                    "Segoe UI",
                    300,
                    255,
                    true,
                );
                if p.show_date {
                    b.text(
                        cn,
                        [left, 143., 400. - left, 24.],
                        13.,
                        "Segoe UI",
                        400,
                        190,
                        true,
                    );
                }
            }
            7 => {
                let h = if p.hour24 {
                    t.hour
                } else {
                    (t.hour + 11) % 12 + 1
                };
                b.text(
                    format!("{h:02}"),
                    [0., 0., 140., 78.],
                    size * 1.35,
                    "Segoe UI Light",
                    300,
                    255,
                    false,
                );
                b.text(
                    format!("{:02}", t.minute),
                    [0., 76., 140., 78.],
                    size * 1.35,
                    "Segoe UI Light",
                    300,
                    255,
                    false,
                );
                b.text(
                    format!(
                        "{:02}{}",
                        t.second,
                        if p.hour24 {
                            ""
                        } else if t.hour < 12 {
                            " AM"
                        } else {
                            " PM"
                        }
                    ),
                    [0., 158., 140., 30.],
                    size * 0.4,
                    "Segoe UI",
                    300,
                    155,
                    false,
                );
                b.text(en, [167., 87., 226., 40.], 19., "Segoe UI", 600, 255, true);
                b.line((167., 132.), (199., 132.), 1., 115, false);
                if p.show_date {
                    b.text(cn, [167., 150., 226., 27.], 13., "Segoe UI", 400, 190, true);
                }
            }
            8 => {
                b.analog(t, 9, true);
                b.center(&time, 132., 190., 18., 255);
                if p.show_date {
                    b.center(cn, 170., 190., 10., 190);
                }
            }
            9 => {
                b.v.push(Primitive::Circle {
                    center: (95., 95.),
                    radius: 87.,
                    width: 1.,
                    opacity: 65,
                });
                let segments = (t.day_fraction() * 360.).floor() as usize;
                let at = |a: f32| {
                    let a = a.to_radians();
                    (95. + a.sin() * 87., 95. - a.cos() * 87.)
                };
                for n in 0..segments {
                    b.line(at(n as f32), at((n + 1) as f32), 3., 255, false);
                }
                b.center(&time, 58., 190., size * 0.55, 255);
                b.center(
                    format!("DAY  {}%", (t.day_fraction() * 100.).floor() as u32),
                    109.,
                    190.,
                    10.,
                    200,
                );
                if p.show_date {
                    b.center(cn, 151., 190., 10., 190);
                }
            }
            10 => {
                b.line((160., 22.), (240., 22.), 1., 115, false);
                b.text(
                    &time,
                    [0., 42., 400., 90.],
                    size * 1.15,
                    "Georgia",
                    300,
                    255,
                    false,
                );
                b.line((160., 141.), (240., 141.), 1., 115, false);
                if p.show_date {
                    b.center(
                        format!("{} · {:02} {}", en, t.day, t.en_month()),
                        156.,
                        400.,
                        12.,
                        190,
                    );
                }
            }
            11 => {
                b.text(
                    &time,
                    [12., 42., 376., 90.],
                    size * 1.08,
                    "Consolas",
                    300,
                    255,
                    true,
                );
                if p.show_date {
                    b.text(
                        format!(
                            "{:04} / {:02} / {:02}  {}",
                            t.year,
                            t.month,
                            t.day,
                            &en[..3].to_uppercase()
                        ),
                        [12., 139., 376., 25.],
                        12.,
                        "Consolas",
                        400,
                        200,
                        true,
                    );
                }
            }
            _ => {}
        }
    }
    b.v
}
pub fn blend(rgb: u32, bg: u32, alpha: u8) -> u32 {
    let a = alpha as u32;
    let c = |shift: u32| {
        (((rgb >> shift) & 255u32) * a + ((bg >> shift) & 255u32) * (255 - a) + 127) / 255
    };
    c(16) << 16 | c(8) << 8 | c(0)
}
/// Native GDI fallback for the reference's external optical-glass layer.
pub fn background(material: Material, y: i32, h: i32) -> u32 {
    let t = (y.max(0) * 255 / h.max(1)).clamp(0, 255) as u8;
    match material {
        Material::None => 0x20242c,
        Material::Liquid => blend(0x29384c, 0x627b98, 255 - t),
        Material::Frosted => blend(0x384453, 0x505b69, 255 - t / 3),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::{Family, Preferences};
    fn stamp() -> Stamp {
        Stamp {
            year: 2024,
            month: 2,
            day: 29,
            hour: 23,
            minute: 59,
            second: 59,
        }
    }
    #[test]
    fn leap_midnight_noon_and_year_boundaries() {
        let t = stamp();
        assert_eq!(t.en_day(), "Thursday");
        assert_eq!(t.time(true, true), "23:59:59");
        assert_eq!(t.time(false, false), "11:59 PM");
        let t = Stamp {
            year: 2027,
            month: 1,
            day: 1,
            hour: 0,
            minute: 0,
            second: 0,
        };
        assert_eq!(t.en_day(), "Friday");
        assert_eq!(t.time(true, false), "12:00:00 AM");
        assert_eq!(Stamp { hour: 12, ..t }.time(false, false), "12:00 PM");
        assert_eq!(t.day_fraction(), 0.);
        assert!(stamp().day_fraction() < 1.);
    }
    #[test]
    fn hands_match_reference_including_seconds() {
        let t = Stamp {
            hour: 3,
            minute: 30,
            second: 30,
            ..stamp()
        };
        assert!((t.hour_angle() - 105.25).abs() < 0.001);
        assert_eq!(t.minute_angle(), 183.);
    }
    #[test]
    fn every_active_catalog_produces_distinct_nonempty_geometry() {
        let p = Profile::default();
        let t = stamp();
        let mut signatures = std::collections::HashSet::new();
        for f in [Family::Lume, Family::GlassBoard] {
            for slot in 0..if f == Family::Lume { 12 } else { 13 } {
                let s = Style { family: f, slot };
                if s.retired() {
                    continue;
                }
                let v = build(s, &p, t, "北京");
                assert!(!v.is_empty(), "{}", s.name());
                let signature = format!("{v:?}");
                assert!(signatures.insert(signature), "duplicate {}", s.name());
            }
        }
        assert_eq!(signatures.len(), 23);
    }
    #[test]
    fn retired_styles_render_simple_using_the_retired_slot_profile() {
        let mut p = Profile::default();
        p.color = 0x123456;
        assert_eq!(
            format!(
                "{:?}",
                build(
                    Style {
                        family: Family::Lume,
                        slot: 3
                    },
                    &p,
                    stamp(),
                    ""
                )
            ),
            format!(
                "{:?}",
                build(
                    Style {
                        family: Family::Lume,
                        slot: 5
                    },
                    &p,
                    stamp(),
                    ""
                )
            )
        );
    }
    #[test]
    fn color_opacity_and_all_materials_are_real_drawing_inputs() {
        assert_eq!(blend(0xffffff, 0x123456, 0), 0x123456);
        assert_eq!(blend(0x123456, 0xffffff, 255), 0x123456);
        let mut c = std::collections::HashSet::new();
        for m in [Material::None, Material::Liquid, Material::Frosted] {
            c.insert(background(m, 25, 190));
        }
        assert_eq!(c.len(), 3);
        assert_ne!(
            background(Material::Liquid, 0, 190),
            background(Material::Liquid, 189, 190)
        );
    }
    #[test]
    fn show_date_hour24_custom_font_are_used() {
        let mut p = Profile {
            show_date: false,
            hour24: false,
            font: "Consolas".into(),
            ..Profile::default()
        };
        let s = Style {
            family: Family::GlassBoard,
            slot: 0,
        };
        let v = build(s, &p, stamp(), "");
        assert_eq!(v.len(), 1);
        assert!(
            matches!(&v[0],Primitive::Text{value,face,..} if value=="11:59:59 PM"&&face=="Consolas")
        );
        p.show_date = true;
        assert_eq!(build(s, &p, stamp(), "").len(), 2);
        let _ = Preferences::default();
    }
}
