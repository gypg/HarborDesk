#![windows_subsystem = "windows"]
//! Private fixture EXE: the shortcut supplies the working directory and the arguments.
fn main() {
    if std::fs::read("pin-fixture.token").ok().as_deref() != Some(b"owned HarborDesk pin test") {
        std::process::exit(2);
    }
    std::fs::write("pin-fixture.argv", std::env::args().skip(1).collect::<Vec<_>>().join("\n")).unwrap();
}
