fn main() {
    match harbor_update_panel::self_check() {
        Ok(()) => println!("PASS update-panel hidden native self-check"),
        Err(error) => {
            eprintln!("FAIL update-panel: {error}");
            std::process::exit(1);
        }
    }
}
