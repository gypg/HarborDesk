//! Offline tests only.  Nothing here opens WLAN or Bluetooth handles; all
//! inputs are fixtures and all timing uses an injected Instant.

use std::time::{Duration, Instant};

use harbor_radio_panel::model::{
    classify_bluetooth_error, classify_wlan_error, empty_detail, normalize_bluetooth,
    normalize_wifi, outcome_for_scan, problem_detail, settings_uri_for, BtDevice, LoadResult,
    Outcome, Page, PanelModel, Problem, ScanWait, WifiNetwork, BLUETOOTH_LIMIT, FETCH_TIMEOUT,
    WIFI_LIMIT,
};

fn wifi(ssid: &str, signal: u8, connected: bool, known: bool) -> WifiNetwork {
    WifiNetwork {
        ssid: ssid.into(),
        signal,
        secured: known,
        connected,
        known,
    }
}

fn bt(name: &str, connected: bool, paired: bool) -> BtDevice {
    BtDevice {
        name: name.into(),
        connected,
        paired,
    }
}

#[test]
fn stale_result_cannot_replace_new_request() {
    let start = Instant::now();
    let mut model = PanelModel::new(Page::Wifi);
    let old = model.begin_load_at(Page::Wifi, start);
    let new = model.begin_load_at(Page::Wifi, start);
    assert!(new.generation > old.generation);

    assert!(!model.apply(LoadResult {
        page: Page::Wifi,
        generation: old.generation,
        outcome: Outcome::Wifi(vec![wifi("old", 10, false, false)]),
    }));
    assert_eq!(model.row_count(Page::Wifi), 0);

    assert!(model.apply(LoadResult {
        page: Page::Wifi,
        generation: new.generation,
        outcome: Outcome::Wifi(vec![wifi("new", 80, true, true)]),
    }));
    assert_eq!(model.row_count(Page::Wifi), 1);
    assert_eq!(model.wifi().items[0].ssid, "new");
    assert!(model.wifi().items[0].connected);
}

#[test]
fn duplicate_result_is_ignored() {
    let mut model = PanelModel::new(Page::Wifi);
    let request = model.begin_load(Page::Wifi);
    assert!(model.apply(LoadResult {
        page: Page::Wifi,
        generation: request.generation,
        outcome: Outcome::Wifi(vec![wifi("home", 70, true, true)]),
    }));
    assert!(!model.apply(LoadResult {
        page: Page::Wifi,
        generation: request.generation,
        outcome: Outcome::Wifi(Vec::new()),
    }));
    assert_eq!(model.row_count(Page::Wifi), 1);
}

#[test]
fn denied_is_not_an_empty_list() {
    let mut model = PanelModel::new(Page::Wifi);
    let request = model.begin_load(Page::Wifi);
    assert!(model.apply(LoadResult {
        page: Page::Wifi,
        generation: request.generation,
        outcome: Outcome::Problem(classify_wlan_error(5)),
    }));
    assert_eq!(model.problem(Page::Wifi), Some(Problem::Denied));
    assert!(!model.is_empty_result(Page::Wifi));
    assert_eq!(
        settings_uri_for(Page::Wifi, model.problem(Page::Wifi)),
        "ms-settings:privacy-location"
    );
    assert!(problem_detail(Page::Wifi, Problem::Denied).contains("权限"));
}

#[test]
fn no_adapter_and_disabled_have_distinct_links() {
    let mut model = PanelModel::new(Page::Bluetooth);
    let request = model.begin_load(Page::Bluetooth);
    assert!(model.apply(LoadResult {
        page: Page::Bluetooth,
        generation: request.generation,
        outcome: Outcome::Problem(Problem::NoAdapter),
    }));
    assert!(!model.is_empty_result(Page::Bluetooth));
    assert_eq!(
        settings_uri_for(Page::Bluetooth, model.problem(Page::Bluetooth)),
        "ms-settings:bluetooth"
    );

    let request = model.begin_load(Page::Bluetooth);
    assert!(model.apply(LoadResult {
        page: Page::Bluetooth,
        generation: request.generation,
        outcome: Outcome::Problem(Problem::Disabled),
    }));
    assert_eq!(model.problem(Page::Bluetooth), Some(Problem::Disabled));
}

#[test]
fn lost_worker_preserves_last_rows_and_never_reports_a_successful_empty_read() {
    for page in Page::ALL {
        let mut model = PanelModel::new(page);
        let empty = model.begin_load(page);
        assert!(model.worker_stopped(empty));
        assert!(!model.is_empty_result(page));
        let read = model.begin_load(page);
        let outcome = match page {
            Page::Wifi => Outcome::Wifi(vec![wifi("Fixture", 50, false, false)]),
            Page::Bluetooth => Outcome::Bluetooth(vec![bt("Fixture", true, true)]),
        };
        assert!(model.apply(LoadResult {
            page,
            generation: read.generation,
            outcome
        }));
        let refresh = model.begin_load(page);
        assert!(!model.worker_stopped(read)); // a stale send failure must not touch the new request
        assert!(model.worker_stopped(refresh));
        assert_eq!(model.problem(page), Some(Problem::WorkerStopped));
        assert_eq!(model.row_count(page), 1);
        assert!(!model.loading(page));
    }
}

#[test]
fn genuine_empty_list_is_reported_as_empty() {
    let mut model = PanelModel::new(Page::Wifi);
    let request = model.begin_load(Page::Wifi);
    assert!(model.apply(LoadResult {
        page: Page::Wifi,
        generation: request.generation,
        outcome: Outcome::Wifi(Vec::new()),
    }));
    assert!(model.is_empty_result(Page::Wifi));
    assert_eq!(model.problem(Page::Wifi), None);
    assert!(empty_detail(Page::Wifi).contains("适配器"));
}

#[test]
fn timeout_then_late_reply_updates_same_generation() {
    let start = Instant::now();
    let mut model = PanelModel::new(Page::Bluetooth);
    let request = model.begin_load_at(Page::Bluetooth, start);
    assert_eq!(
        model.poll_timeout(
            Page::Bluetooth,
            start + FETCH_TIMEOUT - Duration::from_millis(1)
        ),
        None
    );
    assert_eq!(
        model.poll_timeout(Page::Bluetooth, start + FETCH_TIMEOUT),
        Some(request.generation)
    );
    assert_eq!(model.problem(Page::Bluetooth), Some(Problem::TimedOut));
    assert!(!model.is_empty_result(Page::Bluetooth));

    assert!(model.apply(LoadResult {
        page: Page::Bluetooth,
        generation: request.generation,
        outcome: Outcome::Bluetooth(vec![bt("耳机", true, true)]),
    }));
    assert_eq!(model.problem(Page::Bluetooth), None);
    assert_eq!(model.row_count(Page::Bluetooth), 1);
}

#[test]
fn late_reply_after_retry_is_rejected() {
    let start = Instant::now();
    let mut model = PanelModel::new(Page::Wifi);
    let slow = model.begin_load_at(Page::Wifi, start);
    assert!(model
        .poll_timeout(Page::Wifi, start + FETCH_TIMEOUT)
        .is_some());
    let retry = model.begin_load_at(Page::Wifi, start + FETCH_TIMEOUT);
    assert!(retry.generation > slow.generation);

    assert!(!model.apply(LoadResult {
        page: Page::Wifi,
        generation: slow.generation,
        outcome: Outcome::Wifi(vec![wifi("old", 20, false, false)]),
    }));
    assert!(model.apply(LoadResult {
        page: Page::Wifi,
        generation: retry.generation,
        outcome: Outcome::Problem(Problem::TimedOut),
    }));
    assert_eq!(model.problem(Page::Wifi), Some(Problem::TimedOut));
    assert_eq!(model.row_count(Page::Wifi), 0);
}

#[test]
fn wifi_normalization_merges_and_orders() {
    let rows = normalize_wifi(vec![
        wifi("b", 30, false, false),
        wifi("a", 55, false, true),
        wifi("b", 90, true, true),
        WifiNetwork {
            ssid: String::new(),
            signal: 100,
            secured: false,
            connected: false,
            known: false,
        },
    ]);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].ssid, "b");
    assert_eq!(rows[0].signal, 90);
    assert!(rows[0].connected && rows[0].known);
    assert_eq!(rows[1].ssid, "a");
}

#[test]
fn bluetooth_normalization_preserves_same_name_and_orders_connected_first() {
    let rows = normalize_bluetooth(vec![
        bt("键盘", false, true),
        bt("鼠标", true, true),
        bt("鼠标", false, false),
        bt("", false, false),
    ]);
    assert_eq!(rows.iter().filter(|r| r.name == "鼠标").count(), 2);
    assert_eq!(rows[0].name, "鼠标");
    assert!(rows[0].connected);
    assert_eq!(rows[1].name, "键盘");
    assert!(rows[1].paired);
    assert_eq!(rows[2].name, "未命名设备");
}

#[test]
fn limits_are_enforced_without_system_calls() {
    let many_wifi: Vec<_> = (0..WIFI_LIMIT + 8)
        .map(|index| wifi(&format!("net-{index}"), 50, false, false))
        .collect();
    assert_eq!(normalize_wifi(many_wifi).len(), WIFI_LIMIT);

    let many_bt: Vec<_> = (0..BLUETOOTH_LIMIT + 8)
        .map(|index| bt(&format!("device-{index}"), false, true))
        .collect();
    assert_eq!(normalize_bluetooth(many_bt).len(), BLUETOOTH_LIMIT);
}

#[test]
fn error_codes_are_classified_without_opening_devices() {
    assert_eq!(classify_wlan_error(5), Problem::Denied);
    assert_eq!(classify_wlan_error(1244), Problem::Denied);
    assert_eq!(classify_wlan_error(1062), Problem::ServiceUnavailable); // ERROR_SERVICE_NOT_ACTIVE
    assert_eq!(classify_wlan_error(1168), Problem::NoAdapter);
    assert_eq!(classify_wlan_error(5023), Problem::NotReady); // ERROR_INVALID_STATE
    assert_eq!(classify_wlan_error(0x80342002), Problem::Disabled); // ERROR_NDIS_DOT11_POWER_STATE_INVALID
    assert_eq!(classify_wlan_error(1234), Problem::Failed(1234));

    assert_eq!(classify_bluetooth_error(5), Problem::Denied);
    assert_eq!(classify_bluetooth_error(21), Problem::NotReady); // ERROR_NOT_READY
    assert_eq!(classify_bluetooth_error(1168), Problem::NoAdapter);
}

#[test]
fn public_self_check_runs_offline() {
    assert!(harbor_radio_panel::self_check().is_ok());
}

#[test]
fn scan_wait_maps_success_empty_timeout_and_failure() {
    let rows = vec![wifi("home", 72, true, true)];
    assert_eq!(
        outcome_for_scan(ScanWait::Completed(rows.clone())),
        Outcome::Wifi(rows)
    );
    assert_eq!(
        outcome_for_scan(ScanWait::Completed(Vec::new())),
        Outcome::Wifi(Vec::new())
    );
    assert_eq!(
        outcome_for_scan(ScanWait::TimedOut),
        Outcome::Problem(Problem::TimedOut)
    );
    assert_eq!(
        outcome_for_scan(ScanWait::Rejected(5)),
        Outcome::Problem(Problem::Denied)
    );
    assert_eq!(
        outcome_for_scan(ScanWait::Rejected(1062)),
        Outcome::Problem(Problem::ServiceUnavailable)
    );
    // A WLAN reason code is not a Win32 error and must not be classified as
    // denied/no-adapter by accident.
    assert_eq!(
        outcome_for_scan(ScanWait::Failed(5)),
        Outcome::Problem(Problem::ScanFailed(5))
    );
}
