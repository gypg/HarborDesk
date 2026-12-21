#[path = "../../../tools/account44-qa/owned_server.rs"]
mod owned;
use harbor_account_core::{
    now,
    protocol::{self, TokenContext},
    Account, Error, Status, Store,
};
use owned::{OwnedServer, Signer, USER};
use serde_json::json;
fn account(s: &OwnedServer) -> Account {
    let root = test_root::root("contract-data");
    Account::new(s.config.clone(), Store::open(&root).unwrap()).unwrap()
}
fn login(a: &mut Account, s: &OwnedServer) {
    let url = a.begin_login(now()).unwrap();
    assert_eq!(a.snapshot().status, Status::Authorizing);
    let callback = s.authorize(&url);
    a.callback(&callback, now()).unwrap();
    assert_eq!(a.snapshot().status, Status::SignedIn);
}

#[test]
fn real_http_login_rotation_profile_avatar_stats_quota_logout() {
    let s = OwnedServer::start();
    let mut a = account(&s);
    a.restore(now()).unwrap();
    assert_eq!(a.snapshot().status, Status::SignedOut);
    login(&mut a, &s);
    assert_eq!(a.snapshot().profile.as_ref().unwrap().id, USER);
    a.update_name(" 自有 QA 用户 ", now()).unwrap();
    assert_eq!(
        a.snapshot().profile.as_ref().unwrap().display_name,
        "自有 QA 用户"
    );
    a.upload_avatar(owned::png(), now()).unwrap();
    assert!(a
        .snapshot()
        .profile
        .as_ref()
        .unwrap()
        .avatar_data_url
        .starts_with("data:image/png;base64,"));
    assert!(!a.stats("qa-wallpaper", None, now()).unwrap().liked);
    assert!(a.stats("qa-wallpaper", Some(true), now()).unwrap().liked);
    let old = a.store.load().unwrap().1.unwrap().refresh_token.clone();
    a.refresh(now()).unwrap();
    assert_ne!(a.store.load().unwrap().1.unwrap().refresh_token, old);
    let source = format!("{}/lume/wallpapers/official/images/qa.png", s.origin);
    a.authorize_download("qa-wallpaper", &source, now())
        .unwrap();
    assert_eq!(a.quota().unwrap().total, 1);
    let public = serde_json::to_string(&a.snapshot()).unwrap();
    assert!(!public.contains("refresh_token"));
    assert!(!public.contains("owned-qa-access"));
    a.logout().unwrap();
    assert!(a.store.load().unwrap().1.is_none());
    assert_eq!(a.quota().unwrap().total, 1);
    assert_eq!(a.snapshot().error, Some(Error::LocalLogout));
    s.dump("happy-path");
}
#[test]
fn r1_survives_ancillary_failure_and_restart_no_r0_reuse() {
    let s = OwnedServer::start();
    let mut a = account(&s);
    login(&mut a, &s);
    let old = a.store.load().unwrap().1.unwrap().refresh_token.clone();
    s.control.lock().unwrap().rotate_then_profile_failure = true;
    assert_eq!(a.refresh(now()), Err(Error::ServiceUnavailable));
    assert_eq!(a.snapshot().status, Status::SignedIn);
    assert_ne!(a.store.load().unwrap().1.unwrap().refresh_token, old);
    {
        let mut c = s.control.lock().unwrap();
        c.rotate_then_profile_failure = false;
        c.fail.clear();
        c.omit_refresh_id = true;
    }
    let mut reopened = Account::new(s.config.clone(), a.store.clone()).unwrap();
    reopened.restore(now()).unwrap();
    assert_eq!(reopened.snapshot().status, Status::SignedIn);
    assert_eq!(s.control.lock().unwrap().rejected_reuse, 0);
    s.dump("rotation-ancillary-restart");
}
#[test]
fn jwks_outage_does_not_consume_r0_business_403_preserves_device_inactive_clears() {
    let s = OwnedServer::start();
    let mut a = account(&s);
    login(&mut a, &s);
    let old = a.store.load().unwrap().1.unwrap().refresh_token.clone();
    s.control
        .lock()
        .unwrap()
        .fail
        .insert("/.well-known/jwks".into(), 503);
    assert_eq!(a.refresh(now()), Err(Error::ServiceUnavailable));
    assert_eq!(a.store.load().unwrap().1.unwrap().refresh_token, old);
    assert_eq!(s.control.lock().unwrap().token_requests, 1);
    {
        let mut c = s.control.lock().unwrap();
        c.fail.clear();
        c.fail.insert("/api/devices/session".into(), 403);
    }
    assert_eq!(a.check_device(now()), Err(Error::ServiceUnavailable));
    assert!(a.store.load().unwrap().1.is_some());
    {
        let mut c = s.control.lock().unwrap();
        c.fail.clear();
        c.inactive = true;
    }
    assert_eq!(a.check_device(now()), Err(Error::DeviceInactive));
    assert!(a.store.load().unwrap().1.is_none());
    s.dump("jwks-permission-device");
}
#[test]
fn storage_upload_failure_preserves_account_and_old_avatar() {
    let s = OwnedServer::start();
    let mut a = account(&s);
    login(&mut a, &s);
    for status in [401, 403, 503] {
        s.control.lock().unwrap().avatar_put_status = status;
        assert_eq!(
            a.upload_avatar(owned::png(), now()),
            Err(Error::AvatarUploadFailed)
        );
        assert!(a.store.load().unwrap().1.is_some());
        assert_eq!(a.snapshot().profile.as_ref().unwrap().avatar_status, "none");
    }
    s.dump("avatar-storage-errors");
}
#[test]
fn logout_racing_consumed_rotation_cannot_resurrect_and_new_epoch_wins() {
    let s = OwnedServer::start();
    let mut a = account(&s);
    login(&mut a, &s);
    s.control.lock().unwrap().token_delay_ms = 250;
    let store = a.store.clone();
    let ctl = s.control.clone();
    let thread = std::thread::spawn(move || {
        let result = a.refresh(now());
        (a, result)
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while ctl.lock().unwrap().token_requests < 2 {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(3));
    }
    store.clear().unwrap();
    let (a, result) = thread.join().unwrap();
    assert_eq!(result, Err(Error::ConcurrentChange));
    assert!(store.load().unwrap().1.is_none());
    assert_eq!(a.snapshot().status, Status::SignedOut);
    s.dump("logout-rotation-race");
}
#[test]
fn expired_and_foreign_refresh_identity_rejected_and_guest_errors_are_explicit() {
    let s = OwnedServer::start();
    let mut a = account(&s);
    login(&mut a, &s);
    s.control.lock().unwrap().bad_refresh_subject = true;
    assert_eq!(a.refresh(now()), Err(Error::InvalidToken));
    assert!(a.store.load().unwrap().1.is_none());
    let source = format!("{}/lume/wallpapers/official/images/qa.png", s.origin);
    s.control
        .lock()
        .unwrap()
        .fail
        .insert("/api/wallpapers/stats".into(), 503);
    assert_eq!(
        a.stats("qa-wallpaper", None, now()),
        Err(Error::ServiceUnavailable)
    );
    s.control.lock().unwrap().fail.clear();
    s.control.lock().unwrap().quota_limit = 0;
    assert_eq!(
        a.authorize_download("qa-wallpaper", &source, now()),
        Err(Error::WallpaperDownloadQuota)
    );
    assert_eq!(a.quota().unwrap().guest, 0);
    s.dump("invalid-identity-quota-offline");
}
#[test]
fn signed_jwt_rs256_rs512_claims_and_forgery() {
    let signer = Signer::new();
    let c = harbor_account_core::Config::default();
    let n = now();
    let claims = json!({"iss":c.issuer,"aud":[c.client_id,"qa-second"],"azp":c.client_id,"sub":USER,"nonce":"qa-nonce","iat":n,"exp":n+3600});
    let verify = |v: &str| {
        protocol::validate_jwt(
            v,
            &signer.jwks,
            &c,
            TokenContext {
                now: n,
                nonce: "qa-nonce",
                subject: None,
                access: "qa-access",
                code: "qa-code",
            },
        )
    };
    for alg in ["RS256", "RS512"] {
        assert_eq!(verify(&signer.sign(&claims, alg)).unwrap().0, USER);
        for (key, value, error) in [
            ("iss", json!("https://foreign.invalid"), Error::InvalidToken),
            ("exp", json!(n), Error::TokenExpired),
            ("iat", json!(n + 120), Error::InvalidToken),
            ("nonce", json!("wrong"), Error::InvalidToken),
            ("at_hash", json!("wrong"), Error::InvalidToken),
            ("c_hash", json!("wrong"), Error::InvalidToken),
            ("azp", json!("wrong"), Error::InvalidToken),
        ] {
            let mut changed = claims.clone();
            changed[key] = value;
            assert_eq!(verify(&signer.sign(&changed, alg)), Err(error));
        }
        let mut signature = signer.sign(&claims, alg);
        let i = signature.rfind('.').unwrap() + 1;
        signature.replace_range(
            i..i + 1,
            if &signature[i..i + 1] == "A" {
                "B"
            } else {
                "A"
            },
        );
        assert_eq!(verify(&signature), Err(Error::InvalidToken));
    }
}
#[test]
fn first_401_refreshes_once_second_401_expires_and_callback_timeout_is_explicit() {
    let s = OwnedServer::start();
    let mut a = account(&s);
    login(&mut a, &s);
    s.control
        .lock()
        .unwrap()
        .once
        .insert("/api/wallpapers/stats".into(), 401);
    assert!(a.stats("qa-wallpaper", None, now()).is_ok());
    assert_eq!(s.control.lock().unwrap().rotations, 1);
    s.control
        .lock()
        .unwrap()
        .fail
        .insert("/api/wallpapers/stats".into(), 401);
    assert_eq!(
        a.stats("qa-wallpaper", None, now()),
        Err(Error::AuthRequired)
    );
    assert_eq!(s.control.lock().unwrap().rotations, 2);
    assert_eq!(a.snapshot().status, Status::Expired);
    assert!(a.store.load().unwrap().1.is_none());
    let n = now();
    a.begin_login(n).unwrap();
    assert_eq!(a.tick(n + 1800), Err(Error::CallbackExpired));
    assert_eq!(a.snapshot().status, Status::SignedOut);
    s.dump("protected-401-expiry-callback-timeout");
}
#[test]
fn startup_retry_retains_r1_without_claiming_signed_in_and_issuer_change_sends_no_token() {
    let s = OwnedServer::start();
    let mut a = account(&s);
    login(&mut a, &s);
    let store = a.store.clone();
    s.control
        .lock()
        .unwrap()
        .fail
        .insert("/api/userinfo".into(), 503);
    let mut restored = Account::new(s.config.clone(), store.clone()).unwrap();
    assert_eq!(restored.restore(now()), Err(Error::ServiceUnavailable));
    assert_eq!(restored.snapshot().status, Status::SignedOut);
    assert!(restored.snapshot().profile.is_none());
    assert!(restored.snapshot().retry_at.is_some());
    assert!(store.load().unwrap().1.is_some());
    s.control.lock().unwrap().fail.clear();
    restored
        .tick(restored.snapshot().retry_at.unwrap())
        .unwrap();
    assert_eq!(restored.snapshot().status, Status::SignedIn);
    let before = s.control.lock().unwrap().token_requests;
    let mut config = s.config.clone();
    config.client_id = "different-owned-qa-client".into();
    let mut changed = Account::new(config, store).unwrap();
    assert_eq!(changed.restore(now()), Err(Error::InvalidConfig));
    assert_eq!(s.control.lock().unwrap().token_requests, before);
    s.dump("restore-retry-and-config-binding");
}
#[test]
fn refresh_mutex_serializes_two_independent_clients_and_uses_latest_r1() {
    let s = OwnedServer::start();
    let mut a = account(&s);
    login(&mut a, &s);
    let mut b = Account::new(s.config.clone(), a.store.clone()).unwrap();
    let thread = std::thread::spawn(move || {
        let r = b.restore(now());
        (b, r)
    });
    a.refresh(now()).unwrap();
    let (b, result) = thread.join().unwrap();
    assert!(result.is_ok());
    assert_eq!(b.snapshot().status, Status::SignedIn);
    assert_eq!(s.control.lock().unwrap().rotations, 2);
    assert_eq!(s.control.lock().unwrap().rejected_reuse, 0);
    s.dump("independent-refresh-serialization");
}
#[test]
fn actual_loopback_callback_receiver_rejects_wrong_host_then_accepts_single_use_pkce() {
    use std::{
        io::{Read, Write},
        net::{TcpListener, TcpStream},
        time::Duration,
    };
    let mut s = OwnedServer::start();
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    s.config.redirect_uri = format!("http://127.0.0.1:{port}/callback");
    // The owned identity service has a fixed registered callback; create the transaction using that
    // registered URI, then use a separate explicit receiver transaction to validate the HTTP binding.
    let c = s.config.clone();
    let receiver = harbor_account_core::callback::Receiver::bind(&c)
        .unwrap()
        .unwrap();
    let (mut t, url) = protocol::Transaction::begin(&c, now()).unwrap();
    let p = protocol::parameters(url.split_once('?').unwrap().1).unwrap();
    let query = format!(
        "code=owned-receiver-qa-code&state={}&iss={}",
        p["state"],
        protocol::encode(&c.issuer)
    );
    let worker =
        std::thread::spawn(move || receiver.receive(Duration::from_secs(2)).unwrap().unwrap());
    for host in ["foreign.invalid".to_owned(), format!("127.0.0.1:{port}")] {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .write_all(format!("GET /callback?{query} HTTP/1.1\r\nHost: {host}\r\n\r\n").as_bytes())
            .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        assert!(response.starts_with(if host == "foreign.invalid" {
            "HTTP/1.1 400"
        } else {
            "HTTP/1.1 200"
        }));
    }
    let callback = worker.join().unwrap();
    assert!(t.complete(&c, &callback, now()).is_ok());
    assert_eq!(
        t.complete(&c, &callback, now()).err(),
        Some(Error::CallbackInactive)
    );
}

#[test]
fn expired_offline_session_retains_credentials_and_backs_off_until_recovery() {
    let s = OwnedServer::start();
    s.control.lock().unwrap().access_expiry_seconds = 120;
    let mut a = account(&s);
    login(&mut a, &s);
    let old = a.store.load().unwrap().1.unwrap().refresh_token.clone();
    let expires = a.snapshot().access_expires_at.unwrap();
    s.control
        .lock()
        .unwrap()
        .fail
        .insert("/.well-known/jwks".into(), 503);
    // A pre-expiry failure schedules retry; crossing exp during that interval still updates status.
    assert_eq!(a.tick(expires - 2), Err(Error::ServiceUnavailable));
    assert_eq!(a.snapshot().status, Status::SignedIn);
    assert_eq!(a.snapshot().retry_at, Some(expires + 3));
    let count = s.control.lock().unwrap().events.len();
    a.tick(expires).unwrap();
    assert_eq!(a.snapshot().status, Status::Expired);
    a.tick(expires + 2).unwrap();
    assert_eq!(s.control.lock().unwrap().events.len(), count);
    assert!(a.snapshot().profile.is_some());
    assert_eq!(a.store.load().unwrap().1.unwrap().refresh_token, old);
    assert_eq!(a.tick(expires + 3), Err(Error::ServiceUnavailable));
    assert_eq!(a.snapshot().retry_at, Some(expires + 13));
    let count = s.control.lock().unwrap().events.len();
    for t in expires + 4..expires + 13 {
        a.tick(t).unwrap();
    }
    assert_eq!(s.control.lock().unwrap().events.len(), count);
    {
        let mut c = s.control.lock().unwrap();
        c.fail.clear();
        c.access_expiry_seconds = 3600;
    }
    a.tick(expires + 13).unwrap();
    assert_eq!(a.snapshot().status, Status::SignedIn);
    assert_eq!(a.snapshot().retry_at, None);
    assert_eq!(a.snapshot().error, None);
    assert_ne!(a.store.load().unwrap().1.unwrap().refresh_token, old);
    assert_eq!(s.control.lock().unwrap().rejected_reuse, 0);
    s.dump("expiry-offline-backoff-recovery");
}

#[test]
fn http_date_calibrates_skewed_local_clock_for_jwt_refresh_and_quota() {
    let s = OwnedServer::start();

    // 1. Without HTTP Date header, a 2-hour behind local clock fails JWT iat check.
    {
        let mut a = account(&s);
        let skewed_behind = now() - 7200;
        let url = a.begin_login(skewed_behind).unwrap();
        let cb = s.authorize(&url);
        assert_eq!(a.callback(&cb, skewed_behind), Err(Error::InvalidToken));
    }

    // 2. With HTTP Date header from WinHTTP, both behind (-7200s) and ahead (+7200s)
    // local clocks auto-calibrate and complete OIDC login, refresh, device check & quota.
    s.control.lock().unwrap().emit_date_header = true;
    for delta in [-7200i64, 7200i64] {
        let mut a = account(&s);
        let skewed_now = now() + delta;
        let url = a.begin_login(skewed_now).unwrap();
        let cb = s.authorize(&url);
        a.callback(&cb, skewed_now).unwrap();
        let snap = a.snapshot();
        assert_eq!(snap.status, Status::SignedIn);
        let expected_skew = -delta;
        assert!(
            (snap.clock_skew_seconds - expected_skew).abs() <= 5,
            "expected clock_skew near {expected_skew}, got {}",
            snap.clock_skew_seconds
        );
        a.refresh(skewed_now).unwrap();
        assert_eq!(a.snapshot().status, Status::SignedIn);
        let source = format!("{}/lume/wallpapers/official/images/qa.png", s.origin);
        a.authorize_download("qa-wallpaper-skew", &source, skewed_now)
            .unwrap();
        assert_eq!(a.quota().unwrap().total, 1);
    }

    // 3. Small drift within +/-30s deadband clears clock_skew back to 0.
    let mut a = account(&s);
    let probe = a.api.probe_platform(now() + 15).unwrap();
    assert!(probe.discovered);
    assert!(probe.jwks_keys >= 1);
    assert!(probe.server_date.is_some());
    assert_eq!(probe.clock_skew_seconds, 0);
    s.dump("http-date-clock-skew-calibration");
}

#[test]
fn owned_http_idle_tcp_connection_cannot_block_real_winhttp_request() {
    let s = OwnedServer::start();
    let idle = std::net::TcpStream::connect(s.origin.strip_prefix("http://").unwrap()).unwrap();
    let mut c = s.config.clone();
    c.timeout_ms = 500;
    let api = harbor_account_core::api::Api::new(c).unwrap();
    let request = api.request(
        harbor_account_core::http::Target::Jwks,
        "GET",
        "/.well-known/jwks",
        "",
    );
    let keys = api.json(request).unwrap();
    assert_eq!(keys["keys"][0]["kid"], "account44-owned-key");
    // Keep the accepted idle connection open until the real request has completed.
    drop(idle);
    s.dump("idle-connection-does-not-block-request");
}

#[path = "../../../tools/account44-qa/test_root.rs"]
mod test_root;
