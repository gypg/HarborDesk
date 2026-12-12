fn main() {
    #[cfg(windows)]
    let result = (|| {
        let args: Vec<_> = std::env::args_os().skip(1).collect();
        if args.len() != 2 {
            return Err("update-download-qa ARCHIVE QA_OUTPUT".into());
        }
        harbor_update_panel::loopback_qa::actual_package(
            std::path::Path::new(&args[0]),
            std::path::Path::new(&args[1]),
        )
    })();
    #[cfg(not(windows))]
    let result: Result<serde_json::Value, String> = Err("Windows required".into());
    match result {
        Ok(r) => println!("{r}"),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}
