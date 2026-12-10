//! All tunable values are here or overridable from the environment.

use std::env;

pub const DEFAULT_CLIENT_W: i32 = 460;
pub const DEFAULT_CLIENT_H: i32 = 360;
pub const DEFAULT_REFRESH_MS: u32 = 250;
pub const DEFAULT_INITIAL_SECONDS: f64 = 300.0;
pub const DEFAULT_MARGIN: i32 = 24;

#[derive(Debug, Clone)]
pub struct Config {
    pub client_w: i32,
    pub client_h: i32,
    pub refresh_ms: u32,
    pub initial_seconds: f64,
    pub margin: i32,
    pub position: Option<(i32, i32)>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            client_w: DEFAULT_CLIENT_W,
            client_h: DEFAULT_CLIENT_H,
            refresh_ms: DEFAULT_REFRESH_MS,
            initial_seconds: DEFAULT_INITIAL_SECONDS,
            margin: DEFAULT_MARGIN,
            position: None,
        }
    }
}

impl Config {
    /// Optional overrides:
    /// - `HARBOR_CLOCK_WIDGET_X`, `HARBOR_CLOCK_WIDGET_Y`
    /// - `HARBOR_CLOCK_WIDGET_WIDTH`, `HARBOR_CLOCK_WIDGET_HEIGHT`
    /// - `HARBOR_CLOCK_WIDGET_SECONDS`
    /// - `HARBOR_CLOCK_REFRESH_MS`
    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        if let Some(value) = env_i32("HARBOR_CLOCK_WIDGET_WIDTH") {
            cfg.client_w = value.clamp(440, 720);
        }
        if let Some(value) = env_i32("HARBOR_CLOCK_WIDGET_HEIGHT") {
            cfg.client_h = value.clamp(340, 560);
        }
        if let Some(value) = env_u32("HARBOR_CLOCK_REFRESH_MS") {
            cfg.refresh_ms = value.clamp(100, 2000);
        }
        if let Some(value) = env_f64("HARBOR_CLOCK_WIDGET_SECONDS") {
            if value.is_finite() {
                cfg.initial_seconds = value.clamp(1.0, 86400.0);
            }
        }
        let x = env_i32("HARBOR_CLOCK_WIDGET_X");
        let y = env_i32("HARBOR_CLOCK_WIDGET_Y");
        if let (Some(x), Some(y)) = (x, y) {
            cfg.position = Some((x, y));
        }
        cfg
    }
}

fn env_i32(name: &str) -> Option<i32> {
    env::var(name).ok()?.trim().parse::<i32>().ok()
}

fn env_u32(name: &str) -> Option<u32> {
    env::var(name).ok()?.trim().parse::<u32>().ok()
}

fn env_f64(name: &str) -> Option<f64> {
    env::var(name).ok()?.trim().parse::<f64>().ok()
}
