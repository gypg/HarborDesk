//! Bounded, exact-match GSMTC client. stdout contains only redacted JSON.
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::{self, Read};

#[cfg(windows)]
mod fixture;
#[cfg(windows)]
mod native;

const PRODUCT: &str = "HarborDesk.HarborDock.Music";

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    run_id: String,
    source: String,
    op: String,
    title: Option<String>,
    state: Option<String>,
    #[serde(default)]
    product_exe: Option<String>,
    #[serde(default)]
    product_pid: Option<u32>,
}

impl Request {
    fn validate(&self) -> Result<(), &'static str> {
        if self.run_id.len() != 12 || !self.run_id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("invalid_run_id");
        }
        let fixture = format!("HarborDesk.QA.SmtcFixture.{}", self.run_id);
        let decoy = format!("HarborDesk.QA.SmtcDecoy.{}", self.run_id);
        if self.source != PRODUCT && self.source != fixture && self.source != decoy {
            return Err("source_not_allowed");
        }
        if let Some(path) = self.product_exe.as_deref() {
            let path = std::path::Path::new(path);
            if self.source != PRODUCT
                || !path.is_absolute()
                || !path.is_file()
                || !path
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
            {
                return Err("invalid_product_executable");
            }
        }
        if !matches!(
            self.op.as_str(),
            "observe" | "pause" | "play" | "next" | "previous" | "stop"
        ) {
            return Err("operation_not_allowed");
        }
        if self.op != "observe" {
            if self.source == decoy {
                return Err("decoy_is_read_only");
            }
            if !self
                .title
                .as_deref()
                .is_some_and(|title| self.owns_title(title))
            {
                return Err("title_not_allowed");
            }
            if !matches!(
                self.state.as_deref(),
                Some("Playing" | "Paused" | "Stopped")
            ) {
                return Err("state_required");
            }
        }
        Ok(())
    }

    fn owns_title(&self, title: &str) -> bool {
        ["A", "B", "C"]
            .iter()
            .any(|part| title == format!("HD23-{}-{part}.wav", self.run_id))
    }
}

fn refusal(reason: &str) -> Value {
    json!({"status":"refused", "reason":reason, "api_invoked":false})
}

fn run() -> Value {
    let mut raw = String::new();
    if io::stdin().take(8193).read_to_string(&mut raw).is_err() || raw.len() > 8192 {
        return refusal("invalid_input");
    }
    let request: Request = match serde_json::from_str(&raw) {
        Ok(request) => request,
        Err(_) => return refusal("invalid_request"),
    };
    if let Err(reason) = request.validate() {
        return refusal(reason);
    }
    #[cfg(windows)]
    {
        native::execute(&request)
    }
    #[cfg(not(windows))]
    {
        json!({"status":"unsupported", "stage":"windows_required", "api_invoked":false})
    }
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--fixture") {
        #[cfg(windows)]
        {
            println!("{}", fixture::run());
            return;
        }
    }
    println!("{}", run());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> Request {
        Request {
            run_id: "012345abcdef".into(),
            source: PRODUCT.into(),
            op: "pause".into(),
            title: Some("HD23-012345abcdef-A.wav".into()),
            state: Some("Playing".into()),
            product_exe: None,
            product_pid: None,
        }
    }

    #[test]
    fn only_this_runs_exact_titles_and_sources_can_be_controlled() {
        let mut r = request();
        assert!(r.validate().is_ok());
        for title in [
            "personal.wav",
            "HD23-012345abcdee-A.wav",
            "HD23-012345abcdef-A.wav extra",
        ] {
            r.title = Some(title.into());
            assert!(r.validate().is_err());
        }
        r = request();
        r.source = "Some.Other.Player".into();
        assert!(r.validate().is_err());
        r.source = "HarborDesk.QA.SmtcDecoy.012345abcdef".into();
        assert_eq!(r.validate(), Err("decoy_is_read_only"));
        r.op = "observe".into();
        assert!(r.validate().is_ok());
    }

    #[test]
    fn source_alone_or_title_alone_cannot_authorize_a_command() {
        let mut r = request();
        r.state = None;
        assert!(r.validate().is_err());
        r = request();
        r.title = None;
        assert!(r.validate().is_err());
        r = request();
        r.op = "global_media_key".into();
        assert!(r.validate().is_err());
    }
}
