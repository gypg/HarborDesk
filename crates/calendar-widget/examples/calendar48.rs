fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let result=match args.as_slice(){
        []=>harbor_calendar_widget::run(),
        [a] if a=="--restore"=>harbor_calendar_widget::run_restored(),
        [a] if a=="--check"=>harbor_calendar_widget::calendar48_check(),
        [a] if a=="--style-check"=>harbor_calendar_widget::style42_check(),
        [a,path] if a=="--process-seed"||a=="--process-read"=>harbor_calendar_widget::calendar48_process(std::path::Path::new(path),a=="--process-seed"),
        _=>Err("用法：calendar48 [--check|--style-check|--restore|--process-seed DIR|--process-read DIR]".into())
    };
    match result {
        Ok(()) => println!("calendar48 PASS"),
        Err(e) => {
            eprintln!("calendar48 FAIL: {e}");
            std::process::exit(1);
        }
    }
}
