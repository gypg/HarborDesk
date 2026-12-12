//! Exercises the shipping client against an explicitly supplied service.
use harbor_online_music::{Cancel, Client, Config, Quality, Track};
use std::path::Path;
fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let result = (|| -> Result<serde_json::Value, Box<dyn std::error::Error>> {
        if args.len() < 2 {
            return Err("config and operation required".into());
        }
        let client = Client::new(Config::load(Path::new(&args[0]))?)?;
        let cancel = Cancel::default();
        match args[1].as_str() {
            "search" => Ok(serde_json::to_value(client.search(
                args.get(2).ok_or("query required")?,
                args.get(3).map_or(Ok(0), |s| s.parse())?,
                args.get(4).map_or(Ok(20), |s| s.parse())?,
                &cancel,
            )?)?),
            "resolve" => {
                let r = client.resolve(
                    args.get(2).ok_or("id required")?,
                    Quality::parse(args.get(3).ok_or("quality required")?)?,
                    &cancel,
                )?;
                Ok(
                    serde_json::json!({"requested":r.requested,"actual":r.actual,"expires_at":r.expires_at,"extension":r.extension,"size":r.size}),
                )
            }
            "lyrics" => Ok(serde_json::to_value(
                client.lyrics(args.get(2).ok_or("id required")?, &cancel)?,
            )?),
            "prepare" => {
                let id = args.get(2).ok_or("id required")?;
                let q = Quality::parse(args.get(3).ok_or("quality required")?)?;
                let cache = Path::new(args.get(4).ok_or("cache required")?);
                let t = Track {
                    id: id.clone(),
                    title: format!("Owned QA {id}"),
                    artists: "Media47 QA".into(),
                    album: "Contract".into(),
                    duration_ms: 20000,
                };
                Ok(serde_json::to_value(
                    client.prepare(&t, q, cache, &cancel)?,
                )?)
            }
            "cancel" => {
                cancel.cancel();
                let _ = client.search("cancelled", 0, 20, &cancel)?;
                Err("cancel failed".into())
            }
            _ => Err("unknown operation".into()),
        }
    })();
    match result {
        Ok(value) => println!("{}", serde_json::json!({"ok":true,"value":value})),
        Err(e) => {
            let detail = e
                .downcast_ref::<harbor_online_music::Error>()
                .map(|e| serde_json::to_value(e).unwrap());
            println!(
                "{}",
                serde_json::json!({"ok":false,"error":e.to_string(),"detail":detail})
            );
            std::process::exit(1);
        }
    }
}
