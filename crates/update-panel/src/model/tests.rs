use super::*;
use std::{
    collections::VecDeque,
    sync::{atomic::AtomicUsize, Mutex},
};

fn catalog(version: &str) -> Vec<u8> {
    format!(r#"{{"schema":1,"repository":"gypg/HarborDesk","channel":"candidate","version":"{version}","artifact_commit":"0123456789abcdef0123456789abcdef01234567","portable_sha256":"{}","source_sha256":"{}"}}"#,
        "a".repeat(64), "b".repeat(64)).into_bytes()
}

struct Script {
    replies: Mutex<VecDeque<Result<Vec<u8>, TransportError>>>,
    calls: AtomicUsize,
}

impl Script {
    fn new(replies: impl IntoIterator<Item = Result<Vec<u8>, TransportError>>) -> Arc<Self> {
        Arc::new(Self {
            replies: Mutex::new(replies.into_iter().collect()),
            calls: AtomicUsize::new(0),
        })
    }
}

impl Transport for Script {
    fn fetch(&self, context: &FetchContext) -> Result<Vec<u8>, TransportError> {
        context.remaining()?;
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.replies
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected network call")
    }
}

#[derive(Default)]
struct Open {
    calls: Mutex<Vec<String>>,
    fail: AtomicBool,
}

impl LinkOpener for Open {
    fn open(&self, url: &str) -> Result<(), OpenError> {
        self.calls.lock().unwrap().push(url.to_owned());
        if self.fail.load(Ordering::SeqCst) {
            Err(OpenError::System(31))
        } else {
            Ok(())
        }
    }
}

fn wait_until(mut predicate: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while !predicate() {
        assert!(
            Instant::now() < deadline,
            "worker did not finish within 3 seconds"
        );
        thread::sleep(Duration::from_millis(1));
    }
}

fn finish(controller: &mut Controller) {
    wait_until(|| {
        controller.poll();
        !matches!(controller.state(), CheckState::Checking)
    });
}

fn controller(script: Arc<dyn Transport>, opener: Arc<Open>) -> Controller {
    Controller::new("0.6.0-preview.23", script, opener).unwrap()
}

#[test]
fn construction_and_idle_poll_are_inert_and_validate_current_first() {
    let script = Script::new([]);
    let open = Arc::new(Open::default());
    let mut model = controller(script.clone(), open.clone());
    assert_eq!(model.state(), &CheckState::NeverChecked);
    assert!(model.last_success().is_none());
    for _ in 0..100 {
        assert!(!model.poll());
    }
    assert_eq!(script.calls.load(Ordering::SeqCst), 0);
    assert!(open.calls.lock().unwrap().is_empty());
    assert!(Controller::new("0.6.0-preview.023", script, open).is_err());
}

#[test]
fn newer_offer_opens_only_three_explicit_commit_pinned_links() {
    let script = Script::new([Ok(catalog("0.6.0-preview.24"))]);
    let open = Arc::new(Open::default());
    let mut model = controller(script.clone(), open.clone());
    assert_eq!(
        model.open_link(LinkKind::Portable),
        Err(OpenError::NoCurrentOffer)
    );
    assert!(model.start_check());
    finish(&mut model);
    let offer = model.offer().unwrap();
    assert_eq!(offer.version().to_string(), "0.6.0-preview.24");
    assert_eq!(offer.portable().sha256(), "a".repeat(64));
    assert_eq!(offer.source().sha256(), "b".repeat(64));
    let expected = vec![
        offer.portable().url().to_owned(),
        offer.source().url().to_owned(),
        offer.checksums_url().to_owned(),
    ];
    assert!(open.calls.lock().unwrap().is_empty());
    for kind in [LinkKind::Portable, LinkKind::Source, LinkKind::Checksums] {
        model.open_link(kind).unwrap();
    }
    assert_eq!(*open.calls.lock().unwrap(), expected);
    assert_eq!(script.calls.load(Ordering::SeqCst), 1);
    assert!(model.last_success().is_some());
    assert_eq!(model.current_version(), "0.6.0-preview.23");
}

#[test]
fn same_older_and_stable_current_never_authorize_links() {
    for (current, remote, assessment) in [
        ("0.6.0-preview.24", "0.6.0-preview.24", Assessment::Same),
        ("0.6.0-preview.24", "0.6.0-preview.23", Assessment::Older),
        ("0.6.0", "0.6.0-preview.999", Assessment::Older),
    ] {
        let script = Script::new([Ok(catalog(remote))]);
        let open = Arc::new(Open::default());
        let mut model = Controller::new(current, script, open.clone()).unwrap();
        assert!(model.start_check());
        finish(&mut model);
        assert_eq!(model.state(), &CheckState::Complete(assessment));
        for kind in [LinkKind::Portable, LinkKind::Source, LinkKind::Checksums] {
            assert_eq!(model.open_link(kind), Err(OpenError::NoCurrentOffer));
        }
        assert!(model.offer().is_none());
        assert!(open.calls.lock().unwrap().is_empty());
    }
}

#[test]
fn failure_preserves_current_and_separate_success_then_retry_replaces_it() {
    let script = Script::new([
        Ok(catalog("0.6.0-preview.24")),
        Err(TransportError::Network(12029)),
        Ok(catalog("0.6.0-preview.25")),
        Ok(catalog("0.6.0-preview.23")),
    ]);
    let mut model = controller(script, Arc::new(Open::default()));
    assert!(model.start_check());
    finish(&mut model);
    let first = model.last_success().unwrap().checked_at;
    assert!(model.start_check());
    assert!(model.offer().is_none());
    finish(&mut model);
    assert_eq!(
        model.state(),
        &CheckState::Failed(CheckError::Transport(TransportError::Network(12029)))
    );
    assert_eq!(model.last_success().unwrap().checked_at, first);
    assert!(model.offer().is_none());
    assert_eq!(model.current_version(), "0.6.0-preview.23");
    assert!(model.start_check());
    finish(&mut model);
    assert_eq!(
        model.offer().unwrap().version().to_string(),
        "0.6.0-preview.25"
    );
    assert!(model.start_check());
    finish(&mut model);
    assert_eq!(model.state(), &CheckState::Complete(Assessment::Same));
    assert!(matches!(
        model.last_success().unwrap().assessment,
        Assessment::Same
    ));
}

#[test]
fn invalid_future_oversize_and_injected_url_never_become_offers() {
    for bytes in [
        b"broken".to_vec(),
        String::from_utf8(catalog("0.6.0-preview.24"))
            .unwrap()
            .replace("\"schema\":1", "\"schema\":2")
            .into_bytes(),
        vec![b' '; 4097],
        String::from_utf8(catalog("0.6.0-preview.24"))
            .unwrap()
            .replace(
                "\"schema\":1",
                "\"schema\":1,\"url\":\"https://other.invalid/x\"",
            )
            .into_bytes(),
    ] {
        let open = Arc::new(Open::default());
        let mut model = controller(Script::new([Ok(bytes)]), open.clone());
        model.start_check();
        finish(&mut model);
        assert!(matches!(model.state(), CheckState::Failed(_)));
        assert!(model.last_success().is_none());
        assert!(model.offer().is_none());
        assert_eq!(
            model.open_link(LinkKind::Source),
            Err(OpenError::NoCurrentOffer)
        );
        assert!(open.calls.lock().unwrap().is_empty());
    }
}

#[test]
fn numeric_preview_order_uses_core_evaluate() {
    let mut model = Controller::new(
        "0.6.0-preview.9",
        Script::new([Ok(catalog("0.6.0-preview.10"))]),
        Arc::new(Open::default()),
    )
    .unwrap();
    model.start_check();
    finish(&mut model);
    assert_eq!(
        model.offer().unwrap().version().to_string(),
        "0.6.0-preview.10"
    );
}

struct Gate {
    release: Arc<AtomicBool>,
    calls: AtomicUsize,
    finished: Arc<AtomicUsize>,
    cooperate: bool,
}

impl Transport for Gate {
    fn fetch(&self, context: &FetchContext) -> Result<Vec<u8>, TransportError> {
        let call = self.calls.fetch_add(1, Ordering::SeqCst);
        if call == 0 {
            while !self.release.load(Ordering::SeqCst) {
                if self.cooperate {
                    if let Err(error) = context.remaining() {
                        self.finished.fetch_add(1, Ordering::SeqCst);
                        return Err(error);
                    }
                }
                thread::sleep(Duration::from_millis(1));
            }
        }
        self.finished.fetch_add(1, Ordering::SeqCst);
        Ok(catalog(if call == 0 {
            "0.6.0-preview.24"
        } else {
            "0.6.0-preview.25"
        }))
    }
}

fn gate(cooperate: bool) -> Arc<Gate> {
    Arc::new(Gate {
        release: Arc::new(AtomicBool::new(false)),
        calls: AtomicUsize::new(0),
        finished: Arc::new(AtomicUsize::new(0)),
        cooperate,
    })
}

#[test]
fn duplicate_clicks_do_not_spawn_and_fetch_runs_off_the_caller_thread() {
    let transport = gate(true);
    let mut model = controller(transport.clone(), Arc::new(Open::default()));
    assert!(model.start_check());
    wait_until(|| transport.calls.load(Ordering::SeqCst) == 1);
    for _ in 0..100 {
        assert!(!model.start_check());
    }
    assert_eq!(transport.calls.load(Ordering::SeqCst), 1);
    assert_eq!(model.state(), &CheckState::Checking);
    transport.release.store(true, Ordering::SeqCst);
    finish(&mut model);
    assert!(model.offer().is_some());
}

#[test]
fn close_cancels_releases_worker_and_prevents_reopen_or_late_success() {
    let transport = gate(true);
    let weak = Arc::downgrade(&transport);
    let finished = transport.finished.clone();
    let mut model = controller(transport.clone(), Arc::new(Open::default()));
    model.start_check();
    wait_until(|| transport.calls.load(Ordering::SeqCst) == 1);
    let context = model.active.as_ref().unwrap().context.clone();
    model.close();
    model.close();
    assert!(context.is_cancelled());
    assert_eq!(model.state(), &CheckState::Closed);
    assert!(!model.poll());
    assert!(!model.start_check());
    drop(transport);
    drop(model);
    wait_until(|| finished.load(Ordering::SeqCst) == 1 && weak.upgrade().is_none());
}

#[test]
fn timed_out_old_result_cannot_replace_successful_retry() {
    let transport = gate(false);
    let mut model = controller(transport.clone(), Arc::new(Open::default()));
    model.timeout = Duration::from_millis(30);
    model.start_check();
    wait_until(|| transport.calls.load(Ordering::SeqCst) == 1);
    finish(&mut model);
    assert_eq!(
        model.state(),
        &CheckState::Failed(CheckError::Transport(TransportError::Timeout))
    );
    model.timeout = CHECK_TIMEOUT;
    assert!(model.start_check());
    finish(&mut model);
    assert_eq!(
        model.offer().unwrap().version().to_string(),
        "0.6.0-preview.25"
    );
    transport.release.store(true, Ordering::SeqCst);
    wait_until(|| transport.finished.load(Ordering::SeqCst) == 2);
    assert!(!model.poll());
    assert_eq!(
        model.offer().unwrap().version().to_string(),
        "0.6.0-preview.25"
    );
}

#[test]
fn abandoned_window_result_cannot_reach_a_new_controller() {
    let transport = gate(false);
    let mut old = controller(transport.clone(), Arc::new(Open::default()));
    old.start_check();
    wait_until(|| transport.calls.load(Ordering::SeqCst) == 1);
    old.close();
    let mut replacement = controller(Script::new([]), Arc::new(Open::default()));
    transport.release.store(true, Ordering::SeqCst);
    wait_until(|| transport.finished.load(Ordering::SeqCst) == 1);
    assert!(!old.poll());
    assert!(!replacement.poll());
    assert_eq!(replacement.state(), &CheckState::NeverChecked);
}

#[test]
fn dropping_busy_model_cancels_without_joining_and_releases_all_owners() {
    for _ in 0..32 {
        let transport = gate(true);
        let weak = Arc::downgrade(&transport);
        let finished = transport.finished.clone();
        let mut model = controller(transport.clone(), Arc::new(Open::default()));
        model.start_check();
        wait_until(|| transport.calls.load(Ordering::SeqCst) == 1);
        let before = Instant::now();
        drop(model);
        assert!(before.elapsed() < Duration::from_secs(1));
        drop(transport);
        wait_until(|| finished.load(Ordering::SeqCst) == 1 && weak.upgrade().is_none());
    }
}

#[test]
fn opener_error_is_retryable_without_refetch_or_losing_the_offer() {
    let open = Arc::new(Open::default());
    let script = Script::new([Ok(catalog("0.6.0-preview.24"))]);
    let mut model = controller(script.clone(), open.clone());
    model.start_check();
    finish(&mut model);
    open.fail.store(true, Ordering::SeqCst);
    assert_eq!(
        model.open_link(LinkKind::Portable),
        Err(OpenError::System(31))
    );
    assert_eq!(model.link_error(), Some(OpenError::System(31)));
    assert!(model.offer().is_some());
    open.fail.store(false, Ordering::SeqCst);
    model.open_link(LinkKind::Portable).unwrap();
    assert_eq!(model.link_error(), None);
    assert_eq!(script.calls.load(Ordering::SeqCst), 1);
}

#[test]
fn ui_timer_failure_cancels_but_allows_retry() {
    let transport = gate(true);
    let mut model = controller(transport.clone(), Arc::new(Open::default()));
    model.start_check();
    wait_until(|| transport.calls.load(Ordering::SeqCst) == 1);
    model.fail_check(CheckError::WorkerUnavailable);
    wait_until(|| transport.finished.load(Ordering::SeqCst) == 1);
    assert_eq!(
        model.state(),
        &CheckState::Failed(CheckError::WorkerUnavailable)
    );
    model.start_check();
    finish(&mut model);
    assert_eq!(
        model.offer().unwrap().version().to_string(),
        "0.6.0-preview.25"
    );
}

#[test]
fn transport_failure_reasons_remain_distinct_and_have_no_remote_payload() {
    for error in [
        TransportError::Timeout,
        TransportError::Tls,
        TransportError::Redirect,
        TransportError::Http(404),
        TransportError::InvalidResponse,
        TransportError::TooLarge,
        TransportError::Network(12007),
    ] {
        let mut model = controller(Script::new([Err(error.clone())]), Arc::new(Open::default()));
        model.start_check();
        finish(&mut model);
        assert_eq!(
            model.state(),
            &CheckState::Failed(CheckError::Transport(error))
        );
        assert!(model.last_success().is_none());
    }
}
