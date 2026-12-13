//! Default-off explicit Shell transactions and saved, opt-in visibility policy.
//! See README.md for recovery states, scope and evidence requirements.
pub mod fixture;
pub mod model;
#[cfg(windows)]
pub mod shell;
pub mod store;
#[cfg(windows)]
mod window;

#[cfg(windows)]
pub fn run(profile: &std::path::Path) -> Result<(), String> {
    window::run(profile, None)
}

#[cfg(all(windows, feature = "qa-fixture"))]
pub fn run_fixture(profile: &std::path::Path, fixture: &std::path::Path) -> Result<(), String> {
    window::run(profile, Some(fixture))
}

pub fn self_check() -> Result<(), String> {
    use model::{MemoryJournal, Session, ShellPort};
    let port = fixture::MemoryShell::new(false);
    let control = port.clone();
    let mut session = Session::open(port, MemoryJournal::default())?;
    if control.snapshot()?.hidden() {
        return Err("fresh fixture changed".into());
    }
    session.set_hidden(true)?;
    if !control.snapshot()?.hidden() {
        return Err("hide not observed".into());
    }
    session.close()?;
    if control.snapshot()?.hidden() {
        return Err("close did not restore fixture".into());
    }
    Ok(())
}

pub mod policy;
#[cfg(windows)]
pub mod policy_input;

#[cfg(windows)]
pub mod qa_native;

#[cfg(windows)]
pub mod guardian;

#[cfg(windows)]
pub fn recover_guardian(root:&std::path::Path)->Result<(),String>{window::recover_guardian(root)}
