//! Keep direct QA fixture compilations on the same installed Rust Windows LLD linker.
//! Cargo and test fixtures receive the real compiler's stdout, stderr and exit code.
use std::{ffi::OsString, process::Command};

fn has_codegen(args: &[OsString], key: &str) -> bool {
    args.iter().enumerate().any(|(index, arg)| {
        let Some(value) = arg.to_str() else { return false };
        (value == "-C"
            && args.get(index + 1).and_then(|a| a.to_str()).is_some_and(|a| a.starts_with(key)))
            || value.strip_prefix("-C").is_some_and(|a| a.starts_with(key))
    })
}

fn with_linker(mut args: Vec<OsString>, linker: OsString) -> Vec<OsString> {
    if !has_codegen(&args, "linker=") {
        args.push("-C".into());
        let mut flag = OsString::from("linker=");
        flag.push(linker);
        args.push(flag);
    }
    if !has_codegen(&args, "linker-flavor=") {
        args.extend([OsString::from("-C"), OsString::from("linker-flavor=lld-link")]);
    }
    args
}

fn main() {
    let args = with_linker(std::env::args_os().skip(1).collect(), env!("HARBOR_QA_LLD").into());
    let mut command = Command::new(env!("HARBOR_QA_REAL_RUSTC"));
    command.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    match command.status() {
        Ok(status) => std::process::exit(status.code().unwrap_or(1)),
        Err(error) => {
            eprintln!("starting the installed Rust compiler failed: {error}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn values(args: &[&str]) -> Vec<OsString> { args.iter().map(OsString::from).collect() }

    #[test]
    fn direct_fixture_receives_both_linker_options() {
        assert_eq!(with_linker(values(&["fixture.rs", "-o", "fixture.exe"]), "owned lld.exe".into()),
            values(&["fixture.rs", "-o", "fixture.exe", "-C", "linker=owned lld.exe", "-C", "linker-flavor=lld-link"]));
    }

    #[test]
    fn cargo_supplied_linker_and_flavor_are_preserved_exactly() {
        let args = values(&["--crate-name", "owned", "-C", "linker=selected.exe", "-C", "linker-flavor=lld-link"]);
        assert_eq!(with_linker(args.clone(), "fallback.exe".into()), args);
    }

    #[test]
    fn compact_codegen_options_are_not_duplicated() {
        let args = values(&["-Clinker=selected.exe", "-Clinker-flavor=lld-link", "--version"]);
        assert_eq!(with_linker(args.clone(), "fallback.exe".into()), args);
    }

    #[test]
    fn version_queries_keep_the_real_compiler_query() {
        let args = with_linker(values(&["-vV"]), "owned.exe".into());
        assert_eq!(args[0], OsString::from("-vV"));
    }
}
