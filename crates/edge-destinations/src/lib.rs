//! Read-only access to Windows Shell application document lists.
//!
//! `IApplicationDocumentLists` represents Windows Jump List Recent and
//! Frequent documents. It does not expose Edge's browser-session "recently
//! closed tabs" data. No browser profile files are read by this crate.

use std::ffi::OsStr;
use std::process::Command;

#[cfg(windows)]
mod target;
#[cfg(windows)]
pub use target::document_url;

/// A deliberately synthetic AUMID used only by the Windows read-only probe.
/// It does not identify or launch a browser profile.
pub const TEST_AUMID: &str = "HarborDesk.EdgeDestinations.ReadOnlyProbe.v1";

/// The two document-list categories exposed by `IApplicationDocumentLists`.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ListKind {
    Recent,
    Frequent,
}

/// One shell item as surfaced by a Windows application document list.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Destination {
    /// Human-readable shell display name.
    pub name: String,
    /// Absolute parsing name returned by the Shell. It can be a file path or
    /// another Shell parsing target, so it is kept as a string.
    pub target: String,
}

/// Distinguishes a successfully empty list from an unsupported or failed one.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ListResult {
    Items(Vec<Destination>),
    Empty,
    Unavailable { reason: String },
}

/// `IApplicationDocumentLists` has no list kind for browser-closed tabs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClosedTabsAvailability {
    NotExposedByApplicationDocumentLists,
}

/// Snapshot keeps the Windows document categories distinct from browser tabs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EdgeDestinationSnapshot {
    pub recent: ListResult,
    pub frequent: ListResult,
    pub closed_tabs: ClosedTabsAvailability,
}

/// Injectable seam for Shell-backed reads and deterministic synthetic tests.
pub trait DocumentListFacade {
    fn read_documents(&self, app_id: &str, kind: ListKind) -> Result<Vec<Destination>, String>;
}

/// Query the two Windows document-list categories through a facade.
pub fn inspect(facade: &impl DocumentListFacade, app_id: &str) -> EdgeDestinationSnapshot {
    if !valid_app_id(app_id) {
        let state = ListResult::Unavailable {
            reason: "快捷方式未提供有效的系统列表标识".into(),
        };
        return EdgeDestinationSnapshot {
            recent: state.clone(),
            frequent: state,
            closed_tabs: ClosedTabsAvailability::NotExposedByApplicationDocumentLists,
        };
    }
    EdgeDestinationSnapshot {
        recent: classify(facade.read_documents(app_id, ListKind::Recent)),
        frequent: classify(facade.read_documents(app_id, ListKind::Frequent)),
        closed_tabs: ClosedTabsAvailability::NotExposedByApplicationDocumentLists,
    }
}

fn valid_app_id(id: &str) -> bool {
    !id.trim().is_empty() && id.encode_utf16().count() <= 128 && !id.chars().any(char::is_control)
}

fn classify(result: Result<Vec<Destination>, String>) -> ListResult {
    match result {
        Ok(items) if items.is_empty() => ListResult::Empty,
        Ok(items) => ListResult::Items(items),
        Err(reason) => ListResult::Unavailable { reason },
    }
}

/// Construct the opt-in fallback command for Edge's built-in history page.
///
/// The caller supplies the Edge executable and its already-selected profile
/// arguments. They are preserved byte-for-byte and `edge://history/` is
/// appended as one argument. This function does not launch a process or invoke
/// a shell; the caller should execute the returned command only after a user
/// action.
pub fn history_page_command(executable: &OsStr, profile_argv: &[&OsStr]) -> Command {
    let mut command = Command::new(executable);
    command.args(profile_argv).arg("edge://history/");
    command
}

#[cfg(windows)]
mod shell;

/// Read the identity of the shortcut itself, never of its executable or of a guessed browser profile.
#[cfg(windows)]
pub use shell::shortcut_app_id;

/// Read Recent and Frequent for the synthetic test AUMID, without launching
/// Edge or accessing any browser profile data.
#[cfg(windows)]
pub fn probe_test_aumid() -> EdgeDestinationSnapshot {
    read_system_lists(TEST_AUMID)
}

/// Read Recent and Frequent through the Windows Shell for the supplied AUMID.
/// This queries only that application's Jump List document lists.
#[cfg(windows)]
pub fn read_system_lists(app_id: &str) -> EdgeDestinationSnapshot {
    inspect(&shell::SystemDocumentListFacade, app_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::ffi::OsStr;

    #[derive(Default)]
    struct SyntheticFacade {
        lists: HashMap<ListKind, Result<Vec<Destination>, String>>,
        requested: std::cell::RefCell<Vec<(String, ListKind)>>,
    }

    impl DocumentListFacade for SyntheticFacade {
        fn read_documents(&self, app_id: &str, kind: ListKind) -> Result<Vec<Destination>, String> {
            self.requested.borrow_mut().push((app_id.to_owned(), kind));
            self.lists
                .get(&kind)
                .cloned()
                .unwrap_or_else(|| Ok(Vec::new()))
        }
    }

    #[test]
    fn synthetic_recent_and_frequent_items_keep_names_targets_and_category() {
        let facade = SyntheticFacade {
            lists: HashMap::from([
                (
                    ListKind::Recent,
                    Ok(vec![Destination {
                        name: "Synthetic recent title".into(),
                        target: "https://example.invalid/recent-target".into(),
                    }]),
                ),
                (
                    ListKind::Frequent,
                    Ok(vec![Destination {
                        name: "Synthetic frequent title".into(),
                        target: r"C:\Synthetic\frequent-target.html".into(),
                    }]),
                ),
            ]),
            ..SyntheticFacade::default()
        };

        let result = inspect(&facade, TEST_AUMID);

        assert_eq!(
            result.recent,
            ListResult::Items(vec![Destination {
                name: "Synthetic recent title".into(),
                target: "https://example.invalid/recent-target".into(),
            }])
        );
        assert_eq!(
            result.frequent,
            ListResult::Items(vec![Destination {
                name: "Synthetic frequent title".into(),
                target: r"C:\Synthetic\frequent-target.html".into(),
            }])
        );
        assert_eq!(
            *facade.requested.borrow(),
            vec![
                (TEST_AUMID.into(), ListKind::Recent),
                (TEST_AUMID.into(), ListKind::Frequent),
            ]
        );
        assert_eq!(
            result.closed_tabs,
            ClosedTabsAvailability::NotExposedByApplicationDocumentLists
        );
    }

    #[test]
    fn empty_and_unavailable_are_distinct_results() {
        let facade = SyntheticFacade {
            lists: HashMap::from([
                (ListKind::Recent, Ok(Vec::new())),
                (ListKind::Frequent, Err("synthetic HRESULT failure".into())),
            ]),
            ..SyntheticFacade::default()
        };

        let result = inspect(&facade, TEST_AUMID);

        assert_eq!(result.recent, ListResult::Empty);
        assert_eq!(
            result.frequent,
            ListResult::Unavailable {
                reason: "synthetic HRESULT failure".into()
            }
        );
    }

    #[test]
    fn history_fallback_preserves_profile_arguments_and_uses_no_shell() {
        let executable = OsStr::new(r"C:\Synthetic\msedge.exe");
        let profile_argv = [
            OsStr::new("--user-data-dir=C:\\Synthetic\\Edge Profile"),
            OsStr::new("--profile-directory=Profile 3"),
        ];

        let command = history_page_command(executable, &profile_argv);

        assert_eq!(command.get_program(), executable);
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            vec![
                profile_argv[0],
                profile_argv[1],
                OsStr::new("edge://history/"),
            ]
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_test_aumid_read_only_probe_reports_observed_state() {
        let result = probe_test_aumid();
        println!("test_aumid={TEST_AUMID}; snapshot={result:#?}");
        assert_eq!(
            result.closed_tabs,
            ClosedTabsAvailability::NotExposedByApplicationDocumentLists
        );
    }
}
