fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [] => harbor_calendar_widget::run(),
        [a] if a == "--restore" => harbor_calendar_widget::run_restored(),
        [a] if a == "--check" => harbor_calendar_widget::style42_check(),
        [a] if a == "--legacy-check" => harbor_calendar_widget::self_check(),
        _ => Err("用法：calendar42 [--check | --legacy-check | --restore]".into()),
    };
    match result {
        Ok(()) => println!("calendar42 PASS"),
        Err(e) => {
            eprintln!("calendar42 FAIL: {e}");
            std::process::exit(1);
        }
    }
}
