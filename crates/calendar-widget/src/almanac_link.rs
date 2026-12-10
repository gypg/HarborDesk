//! Shell-free link from the selected calendar date to the standalone almanac.

use crate::Date;
use std::{
    io,
    path::PathBuf,
    process::{Child, Command},
};

fn format_date(date: Date) -> Option<String> {
    date.is_valid()
        .then(|| format!("{:04}-{:02}-{:02}", date.year, date.month, date.day))
}

/// Launch the current executable with `--almanac-date YYYY-MM-DD`.
pub fn open_day(date: Date) -> io::Result<Child> {
    let executable = std::env::current_exe()?;
    almanac_command(executable, date)?.spawn()
}

fn almanac_command(executable: PathBuf, date: Date) -> io::Result<Command> {
    let iso_date = format_date(date)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid Gregorian date"))?;
    let mut command = Command::new(executable);
    command.arg("--almanac-date").arg(iso_date);
    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_day_builds_a_shell_free_canonical_argument_list() {
        let command = almanac_command(
            PathBuf::from(r"C:\Program Files\HarborDesk\HarborDock.exe"),
            Date::new(2026, 12, 11).unwrap(),
        )
        .unwrap();
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args, ["--almanac-date", "2026-12-11"]);
        assert_eq!(
            command.get_program(),
            r"C:\Program Files\HarborDesk\HarborDock.exe"
        );
    }

    #[test]
    fn open_day_rejects_invalid_gregorian_dates() {
        let error = almanac_command(
            PathBuf::from("unused.exe"),
            Date {
                year: 2024,
                month: 2,
                day: 30,
            },
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }
}
