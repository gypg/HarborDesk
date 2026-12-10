#![windows_subsystem = "windows"]
//! Private fixture EXE: the shortcut supplies the working directory and the arguments.
fn main() {
    if std::fs::read("pin-fixture.token").ok().as_deref() != Some(b"owned HarborDesk pin test") {
        std::process::exit(2);
    }
    // Each launch gets its own receipt. Counting these in our isolated test
    // directory distinguishes two launches with identical argv from one.
    if std::path::Path::new("pin-fixture.count-enabled").is_file() {
        std::fs::write(format!("pin-fixture.{}.launch", std::process::id()), []).unwrap();
    }
    std::fs::write("pin-fixture.argv", std::env::args().skip(1).collect::<Vec<_>>().join("\n")).unwrap();
}
