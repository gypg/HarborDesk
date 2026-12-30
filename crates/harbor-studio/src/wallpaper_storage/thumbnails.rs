use super::{is_supported_wallpaper_ext, normalize_wallpaper_path_str, wallpaper_library_revision};
use harbor_moments_media::{DecodeLimits, MediaError, PhotoDecoder};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::Mutex;
use std::time::SystemTime;

const MAX_ITEMS: usize = 120;
const MAX_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
struct Key {
    path: String,
    bytes: u64,
    modified: SystemTime,
    revision: u64,
}

impl Key {
    fn read(path: &Path) -> Result<Self, String> {
        let revision = wallpaper_library_revision();
        let meta = path.metadata().map_err(|error| error.to_string())?;
        if !meta.is_file() || meta.len() == 0 {
            return Err("壁纸文件不可用".into());
        }
        Ok(Self {
            path: normalize_wallpaper_path_str(path).to_ascii_lowercase(),
            bytes: meta.len(),
            modified: meta.modified().map_err(|error| error.to_string())?,
            revision,
        })
    }
}

#[derive(Default)]
struct Cache {
    entries: VecDeque<(Key, String)>,
    bytes: usize,
}

impl Cache {
    fn get(&mut self, key: &Key) -> Option<String> {
        let position = self.entries.iter().position(|entry| &entry.0 == key)?;
        let hit = self.entries.remove(position)?;
        let data = hit.1.clone();
        self.entries.push_back(hit);
        Some(data)
    }

    fn put(&mut self, key: Key, data: &str, budget: usize) {
        if data.len() > budget {
            return;
        }
        if let Some(position) = self
            .entries
            .iter()
            .position(|entry| entry.0.path == key.path)
        {
            if let Some((_, previous)) = self.entries.remove(position) {
                self.bytes -= previous.len();
            }
        }
        while self.entries.len() >= MAX_ITEMS || self.bytes + data.len() > budget {
            if let Some((_, previous)) = self.entries.pop_front() {
                self.bytes -= previous.len();
            }
        }
        self.bytes += data.len();
        self.entries.push_back((key, data.to_owned()));
    }
}

fn decode(path: &str) -> Result<String, String> {
    let shell = || crate::desktop_tools::load_wallpaper_thumbnail_data_url(path, 360, 204);
    if crate::live_wallpaper::media_kind_for_path(path) == "video" {
        return shell();
    }
    let limits = DecodeLimits {
        max_dimension: 360,
        max_pixels: 360 * 360,
    };
    let frame = match PhotoDecoder::decode_with_limits(path, limits) {
        Ok(frame) => frame,
        Err(error @ MediaError::AllocationLimit { .. }) => return Err(error.to_string()),
        Err(_) => return shell(),
    };
    let mut pixels = frame.pixels_bgra().to_vec();
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        let alpha = u16::from(pixel[3]);
        if alpha > 0 && alpha < 255 {
            for channel in &mut pixel[..3] {
                *channel = ((u16::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
    let png = crate::apps::encode_rgba_png(frame.width(), frame.height(), &pixels);
    Ok(format!(
        "data:image/png;base64,{}",
        crate::apps::base64_encode(&png)
    ))
}

pub(crate) fn load_wallpaper_thumb_cached(input: &str) -> Result<String, String> {
    static CACHE: Mutex<Cache> = Mutex::new(Cache {
        entries: VecDeque::new(),
        bytes: 0,
    });
    let path = Path::new(input.trim());
    if !path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(is_supported_wallpaper_ext)
    {
        return Err("不支持的壁纸路径".into());
    }
    let key = Key::read(path)?;
    if let Some(hit) = CACHE
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get(&key)
    {
        return Ok(hit);
    }
    let data = decode(input.trim())?;
    if Key::read(path)? != key {
        return Err("壁纸已更换，请刷新后重试".into());
    }
    CACHE
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .put(key, &data, MAX_BYTES);
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn thumbnail_cache_retains_recent_items_and_checks_every_version_field() {
        let key = |number: usize| Key {
            path: number.to_string(),
            bytes: 8,
            modified: UNIX_EPOCH,
            revision: 1,
        };
        let mut cache = Cache::default();
        for number in 0..MAX_ITEMS {
            cache.put(key(number), "abc", MAX_BYTES);
        }
        assert_eq!(cache.get(&key(0)).as_deref(), Some("abc"));
        cache.put(key(MAX_ITEMS), "def", MAX_BYTES);
        assert_eq!(cache.entries.len(), MAX_ITEMS);
        assert!(cache.get(&key(1)).is_none());
        assert!(cache.get(&Key { bytes: 9, ..key(0) }).is_none());
        assert!(cache
            .get(&Key {
                modified: UNIX_EPOCH + Duration::from_secs(1),
                ..key(0)
            })
            .is_none());
        assert!(cache
            .get(&Key {
                revision: 2,
                ..key(0)
            })
            .is_none());
        assert!(cache.get(&key(0)).is_some());
        cache.put(key(1), "gh", 5);
        assert_eq!(cache.bytes, 5);
        cache.put(key(1), "j", 5);
        cache.put(key(2), "oversized", 5);
        assert_eq!(cache.bytes, 4);
        assert_eq!(cache.get(&key(0)).as_deref(), Some("abc"));
    }
}
