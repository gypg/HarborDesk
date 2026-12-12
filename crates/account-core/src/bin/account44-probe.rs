//! Readable CLI probe for the standalone Rust account service; all storage paths are explicit.
use harbor_account_core::{now, Account, Config, Error, Result, Store};
use serde_json::json;
use std::path::PathBuf;
fn run() -> Result<serde_json::Value> {
    let a: Vec<_> = std::env::args().collect();
    let get = |key: &str| a.windows(2).find(|p| p[0] == key).map(|p| p[1].clone());
    let root = PathBuf::from(get("--storage").ok_or(Error::InvalidCommand)?);
    let store = Store::open(&root)?;
    let config = if let Some(p) = get("--config") {
        Config::load(&PathBuf::from(p))?
    } else {
        Config::default()
    };
    let cmd = a.get(1).map(String::as_str).ok_or(Error::InvalidCommand)?;
    match cmd {
        "reserve" => {
            let count: u32 = get("--count")
                .unwrap_or("1".into())
                .parse()
                .map_err(|_| Error::InvalidCommand)?;
            for _ in 0..count {
                let r = store.reserve((now() + 28800) / 86400, "account44-owned-process-qa", 10)?;
                store.finish(&r, false)?;
            }
            Ok(json!({"ok":true,"quota":store.quota()?}))
        }
        "quota" => Ok(json!({"ok":true,"quota":store.quota()?})),
        "clear" => {
            store.clear()?;
            Ok(json!({"ok":true,"credentials_present":store.load()?.1.is_some()}))
        }
        "dpapi" => {
            let input = b"account44-owned-qa-dpapi-roundtrip";
            let encrypted = store.protect(input)?;
            let decoded = store.unprotect(&encrypted)?;
            if decoded != input {
                return Err(Error::CredentialCorrupt);
            }
            Ok(
                json!({"ok":true,"native_dpapi":true,"ciphertext_sha256":harbor_account_core::crypto::digest(&encrypted,false).iter().map(|b|format!("{b:02x}")).collect::<String>()}),
            )
        }
        "begin" => {
            let mut account = Account::new(config, store)?;
            Ok(
                json!({"ok":true,"authorization_url":account.begin_login(now())?,"snapshot":account.snapshot(),"callback_delivery":"keep the native panel open for the matching login transaction"}),
            )
        }
        "restore" => {
            let mut account = Account::new(config, store)?;
            let result = account.restore(now());
            Ok(json!({"ok":result.is_ok(),"error":result.err(),"snapshot":account.snapshot()}))
        }
        _ => Err(Error::InvalidCommand),
    }
}
fn main() {
    match run() {
        Ok(v) => println!("{}", serde_json::to_string(&v).unwrap()),
        Err(e) => {
            println!("{}", json!({"ok":false,"error":e}));
            std::process::exit(1);
        }
    }
}
