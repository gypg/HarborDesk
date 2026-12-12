fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [a] if a == "--self-check" => harbor_clock_widget::self_check(),
        [a] if a == "--run" => harbor_clock_widget::run(),
        [a, path] if a == "--restart-seed" || a == "--restart-readback" => {
            harbor_clock_widget::self_check_restart(
                std::path::Path::new(path),
                a == "--restart-readback",
            )
        }
        _ => {
            eprintln!("usage: clock40 --self-check | --run | --restart-seed ABSOLUTE_PRIVATE_DIR | --restart-readback ABSOLUTE_PRIVATE_DIR");
            std::process::exit(2)
        }
    };
    match result {
        Ok(()) => println!("clock40 {} PASS", args[0]),
        Err(e) => {
            eprintln!("clock40 FAIL: {e}");
            std::process::exit(1)
        }
    }
}
