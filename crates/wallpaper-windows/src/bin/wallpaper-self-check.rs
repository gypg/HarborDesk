use harbor_wallpaper_windows::WindowsWallpaperBackend;

fn main() {
    match WindowsWallpaperBackend::connect().and_then(|mut backend| backend.self_check()) {
        Ok(check) => println!(
            "IDesktopWallpaper available; active_displays={}; per_monitor_api={}; placement_api={}",
            check.monitor_count, check.per_monitor_wallpaper_api, check.global_placement_api
        ),
        Err(error) => {
            eprintln!("IDesktopWallpaper self-check failed: {error}");
            std::process::exit(1);
        }
    }
}
