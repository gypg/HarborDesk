//! Pure handling of a finished system-location attempt.
//!
//! The window thread owns the consent session; this module only decides what a
//! terminal result means for the candidate list and status line. It never sees
//! a `Session` and never returns a place that could be committed automatically:
//! a successful fix becomes a *candidate* only, and a failure returns no place
//! at all, so the committed manual selection cannot be replaced by this path.

use crate::model::{Place, SystemFix};

/// What the panel should show after one attempt.
#[derive(Clone, Debug, PartialEq)]
pub struct FixUpdate {
    /// A single candidate row, or `None` when the user's previous list must
    /// stay exactly as it was.
    pub candidate: Option<Place>,
    /// Status text. Always says the old place is kept on failure.
    pub note: String,
}

/// Classifies a terminal result without mutating any session state.
pub fn classify(result: Result<SystemFix, String>) -> FixUpdate {
    match result {
        Ok(fix) => match fix.to_place() {
            Ok(place) => FixUpdate {
                candidate: Some(place),
                note: "已取得 Windows 系统位置，精度见候选行；选中后点“使用所选地点”才会覆盖当前地点。"
                    .to_owned(),
            },
            Err(error) => FixUpdate {
                candidate: None,
                note: format!("系统位置不可用：{error}（保留原地点）"),
            },
        },
        Err(error) => FixUpdate {
            candidate: None,
            note: format!("Windows 位置服务失败：{error}。保留原地点，不会改用 IP 猜测。"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{local_search, PlaceSource};
    use crate::Session;

    fn manual() -> Place {
        local_search("内江市 东兴区", 8)
            .places
            .into_iter()
            .find(|p| p.name == "东兴区" && p.parent.contains("内江"))
            .expect("bundled index")
    }

    fn sample_fix() -> SystemFix {
        SystemFix {
            latitude: 29.6,
            longitude: 105.1,
            accuracy_m: 18.0,
        }
    }

    #[test]
    fn success_is_only_a_candidate_and_keeps_the_committed_place() {
        let chosen = manual();
        let mut session = Session::default();
        session.select(chosen.clone()).unwrap();

        let update = classify(Ok(sample_fix()));
        let candidate = update.candidate.expect("valid fix becomes a candidate");
        assert_eq!(candidate.source, PlaceSource::WindowsLocation);
        assert_eq!(session.place.as_ref(), Some(&chosen));
        assert!(update.note.contains("使用所选地点"));
    }

    #[test]
    fn denial_cancel_timeout_and_bad_fix_all_preserve_the_place() {
        let chosen = manual();
        let mut session = Session::default();
        session.select(chosen.clone()).unwrap();

        for message in [
            "系统位置权限被拒绝".to_owned(),
            "已取消系统位置请求，保留原地点".to_owned(),
            "获取系统位置超时".to_owned(),
        ] {
            let update = classify(Err(message));
            assert!(update.candidate.is_none());
            assert!(update.note.contains("保留原地点"));
            assert_eq!(session.place.as_ref(), Some(&chosen));
        }

        let invalid = SystemFix {
            latitude: 91.0,
            longitude: 105.1,
            accuracy_m: 10.0,
        };
        let update = classify(Ok(invalid));
        assert!(update.candidate.is_none());
        assert_eq!(session.place.as_ref(), Some(&chosen));
    }

    #[test]
    fn cancelled_note_is_distinct_from_timeout() {
        let cancelled = classify(Err("已取消系统位置请求，保留原地点".to_owned()));
        let timed_out = classify(Err("获取系统位置超时".to_owned()));
        assert_ne!(cancelled.note, timed_out.note);
        assert!(cancelled.note.contains("取消"));
        assert!(timed_out.note.contains("超时"));
    }
}
