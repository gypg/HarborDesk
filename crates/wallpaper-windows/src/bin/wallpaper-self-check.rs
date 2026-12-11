use harbor_wallpaper_windows::WindowsWallpaperBackend;

fn main() {
    match WindowsWallpaperBackend::connect().and_then(|mut backend| backend.self_check()) {
        Ok(check) => println!(
            "IDesktopWallpaper available; active_displays={}; per_monitor_api={}; placement_api={}; service_state={:?}; system_background={:?}; static_picture_supported={}",
            check.monitor_count,
            check.per_monitor_wallpaper_api,
            check.global_placement_api,
            check.wallpaper_service_state,
            check.system_background_mode,
            check.static_picture_mode_supported,
        ),
        Err(error) => {
            eprintln!("IDesktopWallpaper self-check failed: {error}");
            std::process::exit(1);
        }
    }
}
