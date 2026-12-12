fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [] => harbor_countdown_days::run(),
        [a] if a == "--restore" => harbor_countdown_days::run_restored(),
        [a] if a == "--check" => harbor_countdown_days::style42_check(),
        [a] if a == "--legacy-check" => harbor_countdown_days::self_check(),
        _ => Err("用法：countdown42 [--check | --legacy-check | --restore]".into()),
    };
    match result {
        Ok(()) => println!("countdown42 PASS"),
        Err(e) => {
            eprintln!("countdown42 FAIL: {e}");
            std::process::exit(1);
        }
    }
}
