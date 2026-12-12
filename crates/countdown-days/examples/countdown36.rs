//! Crate-only native launcher for P4 countdown integration and QA.
fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [] => harbor_countdown_days::run(),
        [arg] if arg == "--countdown-days" => harbor_countdown_days::run(),
        [arg] if arg == "--check" || arg == "--countdown-days-check" => {
            harbor_countdown_days::self_check()
                .map(|()| println!("PASS countdown36 model, storage and native controls"))
        }
        _ => Err("usage: countdown36 [--check | --countdown-days]".into()),
    };
    if let Err(error) = result {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
