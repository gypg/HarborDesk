fn main() {
    match harbor_settings_panel::self_check() {
        Ok(()) => {
            println!("{{\"status\":\"PASS\",\"private_desktop\":true,\"temporary_profile\":true}}")
        }
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}
