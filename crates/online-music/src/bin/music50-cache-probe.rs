use harbor_online_music::{stream::{Entry,BLOCK},Client,Config,Cancel,Cached};
use serde_json::json;
use std::path::PathBuf;
fn main(){
    let a=std::env::args().skip(1).collect::<Vec<_>>();
    let value=(||->Result<serde_json::Value,harbor_online_music::Error>{
        if a.len()!=3 {panic!("config entry-or-media fill|restore|verify required");}
        let config=Config::load(&PathBuf::from(&a[0]))?;let client=Client::new(config.clone())?;let path=PathBuf::from(&a[1]);
        if a[2]=="verify"{let cached=Cached::load(&path.with_extension("online-v1.json"))?;client.verify_cached(&cached,&path)?;return Ok(json!({"verified":true}));}
        let entry=Entry::load(&path)?;
        if a[2]=="restore"{return Ok(json!({"path":client.cached_stream(&entry,&path)?}));}
        let cancel=Cancel::default();let prepared=client.open_stream(&entry,&path,&cancel)?;
        if matches!(a[2].as_str(),"logout"|"replace-device"){
            let vault=harbor_online_music::credentials::Vault::open(config.credential_store.as_ref().expect("owned credential store required"))?;
            if a[2]=="logout"{vault.clear()?;}else{let(epoch,mut session)=vault.load(&entry.provider)?;session.device["comm"]["uid"]=json!("owned-replacement-device");vault.replace(epoch,Some(session))?;}
            let code=prepared.source.read_at(BLOCK,&mut [0u8;16]).expect_err("stale stream continued after platform epoch changed");
            cancel.cancel();return Ok(json!({"blocked":code,"ranges":prepared.source.stats()}));
        }
        let mut jobs=Vec::new();
        for parity in 0..2 {let source=prepared.source.clone();jobs.push(std::thread::spawn(move||{
            let mut bytes=vec![0u8;BLOCK as usize];let mut offset=parity*BLOCK;
            while offset<source.length(){source.read_at(offset,&mut bytes)?;offset+=2*BLOCK;}
            Ok::<_,harbor_online_music::Error>(())
        }));}
        for j in jobs{j.join().expect("range reader panicked")?;}
        let stats=prepared.source.stats();let result=json!({"ranges":stats,"restored":client.cached_stream(&entry,&path).ok().flatten()});
        cancel.cancel();Ok(result)
    })();
    match value {Ok(v)=>println!("{}",json!({"ok":true,"value":v})),Err(e)=>{println!("{}",json!({"ok":false,"detail":e}));std::process::exit(1);}}
}
