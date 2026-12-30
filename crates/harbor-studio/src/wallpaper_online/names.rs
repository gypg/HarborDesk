use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

type SavedNames = HashMap<String, PathBuf>;

fn store_path() -> Option<PathBuf> {
    harbor_app_preferences::resolve_data_root_from_env()
        .map(|root| root.join("Wallpaper").join("online_names.json"))
}

fn saved() -> &'static Mutex<Arc<SavedNames>> {
    static FILES: OnceLock<Mutex<Arc<SavedNames>>> = OnceLock::new();
    FILES.get_or_init(|| {
        let initial = store_path()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Mutex::new(Arc::new(initial))
    })
}

pub(super) fn snapshot() -> Arc<SavedNames> {
    saved().lock().unwrap_or_else(|error| error.into_inner()).clone()
}

pub(super) fn remember(id: &str, path: &Path) {
    let Some(store) = store_path() else { return };
    let mut entries = saved().lock().unwrap_or_else(|error| error.into_inner());
    let files = Arc::make_mut(&mut entries);
    files.retain(|_, saved_path| saved_path != path);
    files.insert(id.to_string(), path.to_owned());
    if let Ok(bytes) = serde_json::to_vec(files) {
        let temp = store.with_extension("json.tmp");
        if std::fs::write(&temp, bytes).is_ok() {
            let _ = std::fs::rename(temp, store);
        }
    }
}

const TERMS: &[(&str, &str)] = &[
    ("blue_archive", "碧蓝档案"), ("arknights:_endfield", "明日方舟：终末地"),
    ("arknights", "明日方舟"), ("genshin_impact", "原神"), ("honkai:_star_rail", "崩坏：星穹铁道"),
    ("azur_lane", "碧蓝航线"), ("touhou", "东方幻想乡"), ("hatsune_miku", "初音未来"),
    ("cyberpunk", "赛博朋克"), ("neon_city", "霓虹都市"), ("neon_lights", "霓虹灯"),
    ("aerial_fireworks", "夜空烟花"), ("fireworks", "烟花"), ("cherry_blossoms", "樱花"),
    ("black_kimono", "黑色和服"), ("kimono", "和服"), ("angel_wings", "天使羽翼"),
    ("angel", "天使"), ("fantasy", "幻想"), ("science_fiction", "科幻"),
    ("starry_sky", "星空"), ("milky_way", "银河"), ("galaxy", "星系"), ("space", "太空"),
    ("full_moon", "满月"), ("moon", "月亮"), ("night_sky", "夜空"), ("sunset", "日落"),
    ("sunrise", "日出"), ("dusk", "黄昏"), ("blue_sky", "蓝天"), ("clouds", "云海"),
    ("mountain", "山峰"), ("mountains", "群山"), ("forest", "森林"), ("tree", "树木"),
    ("flower_field", "花海"), ("flowers", "鲜花"), ("waterfall", "瀑布"), ("lake", "湖泊"),
    ("river", "河流"), ("ocean", "海洋"), ("sea", "大海"), ("beach", "海滩"),
    ("cityscape", "城市风光"), ("city", "城市"), ("street", "街道"), ("building", "建筑"),
    ("train", "列车"), ("car", "汽车"), ("sports_car", "跑车"), ("motorcycle", "摩托车"),
    ("rain", "雨景"), ("snow", "雪景"), ("winter", "冬日"), ("autumn", "秋日"),
    ("spring", "春日"), ("summer", "夏日"), ("night", "夜景"), ("sky", "天空"),
    ("nature", "自然"), ("landscape", "风景"), ("scenery", "风光"), ("abstract", "抽象"),
    ("minimalism", "极简"), ("pixel_art", "像素画"), ("digital_art", "数字艺术"),
    ("anime", "动漫"), ("game", "游戏"), ("mecha", "机甲"), ("sword", "长剑"),
    ("cat", "猫咪"), ("dog", "狗狗"), ("bird", "飞鸟"), ("butterfly", "蝴蝶"),
    ("umbrella", "雨伞"), ("wings", "羽翼"), ("black_hair", "黑发"), ("white_hair", "白发"),
    ("silver_hair", "银发"), ("blue_hair", "蓝发"), ("pink_hair", "粉发"), ("blonde_hair", "金发"),
    ("blue_eyes", "蓝眸"), ("red_eyes", "红眸"), ("portrait", "人像"),
];

pub(super) fn search(query: &str, tags: bool) -> String {
    query.split_whitespace().map(|word| {
        let english = TERMS.iter().find_map(|&(key, label)| (label == word).then_some(key))
            .unwrap_or(match word {
                "二次元" | "动漫二次元" => "anime",
                "自然风景" => "landscape",
                "夜晚" => "night",
                "雨" | "下雨" => "rain",
                "雪" | "下雪" => "snow",
                "猫" => "cat",
                "狗" => "dog",
                _ => word,
            });
        if tags { english.to_string() } else { english.replace('_', " ") }
    }).collect::<Vec<_>>().join(" ")
}

pub(super) fn labels(tags: &[String]) -> Vec<String> {
    let keys = tags.iter().map(|tag| tag.trim().to_ascii_lowercase().replace(' ', "_"))
        .collect::<std::collections::HashSet<_>>();
    let mut names: Vec<String> = Vec::new();
    for &(key, label) in TERMS {
        if keys.contains(key) && !names.iter().any(|name| name.contains(label)) {
            names.push(label.to_string());
            if names.len() == 5 {
                break;
            }
        }
    }
    names
}

pub(super) fn anime_title(tags: &[String]) -> String {
    let named = labels(tags);
    if named.is_empty() { "动漫插画".to_string() } else { named[..named.len().min(3)].join(" · ") }
}

pub(super) fn custom_path(target: &Path, name: &str) -> Result<PathBuf, String> {
    let extension = target.extension().and_then(|ext| ext.to_str()).ok_or("缺少壁纸文件格式")?;
    let raw = name.trim();
    let stem = match raw.rsplit_once('.') {
        Some((prefix, suffix)) if suffix.eq_ignore_ascii_case(extension) => prefix,
        _ => raw,
    };
    let device = stem.split('.').next().unwrap_or_default().trim().to_ascii_uppercase();
    let reserved = matches!(device.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|prefix| device.strip_prefix(prefix)
            .is_some_and(|suffix| suffix.len() == 1 && suffix.as_bytes()[0].is_ascii_digit()));
    if reserved || stem.is_empty() || stem.encode_utf16().count() > 92
        || crate::wallpaper_storage::sanitize_segment(stem, "") != stem
    {
        return Err("请填写有效的壁纸名称，最多 92 个字符，不能包含路径或 Windows 保留名称".into());
    }
    let path = target.with_file_name(format!("{stem}.{extension}"));
    if path.try_exists().map_err(|error| error.to_string())? {
        return Err("同名壁纸已存在，请换一个名称".into());
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_pick_subjects_and_search_uses_source_tags() {
        let title = |tags: &str| anime_title(&tags.split_whitespace().map(String::from).collect::<Vec<_>>());
        assert_eq!(title("1girl black_hair black_kimono"), "黑色和服 · 黑发");
        assert_eq!(title("1girl angel_wings blue_archive wings"), "碧蓝档案 · 天使羽翼");
        assert_eq!(title("1girl aerial_fireworks bare_shoulders"), "夜空烟花");
        assert_eq!(title("1girl ^^^ unknown"), "动漫插画");
        assert_eq!(search("星空 原神", true), "starry_sky genshin_impact");
        assert_eq!(search("霓虹都市 夜景", false), "neon city night");
        assert_eq!(search("unknown", false), "unknown");
    }

    #[test]
    fn names_stay_in_category_and_keep_the_actual_format() {
        let target = Path::new("游戏").join("原图.png");
        assert_eq!(custom_path(&target, "夜色.PNG").unwrap(), target.with_file_name("夜色.png"));
        for invalid in ["", "../其他", r"..\其他", "CON", "NUL.txt", "Lpt3", "test:", "test."] {
            assert!(custom_path(&target, invalid).is_err(), "{invalid}");
        }
    }
}
