//! Standalone calendar crate entry for targeted .38 validation.
fn main() {
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    let result = match arguments.as_slice() {
        [] => harbor_calendar_widget::run(),
        [flag] if flag == "--self-check" => harbor_calendar_widget::self_check(),
        [flag, ..]
            if matches!(
                flag.as_str(),
                "--todo" | "--todo-date" | "--almanac-date" | "--recurring-date"
            ) =>
        {
            Err("这些入口由 HarborDock 主程序提供；请在集成程序中打开待办/黄历/重复任务".into())
        }
        _ => Err("用法：calendar38 [--self-check]".into()),
    };
    match result {
        Ok(()) => println!("calendar38: PASS"),
        Err(error) => {
            eprintln!("calendar38: FAIL: {error}");
            std::process::exit(1);
        }
    }
}
