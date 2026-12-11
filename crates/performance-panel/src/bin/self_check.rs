fn main() {
    if let Err(error) = harbor_performance_panel::self_check() {
        eprintln!("FAIL: {error}");
        std::process::exit(1);
    }
    println!("PASS hidden native performance-panel controls, real OS samples and inactive timer lifecycle");
}
