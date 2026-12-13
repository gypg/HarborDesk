//! Real Media Foundation playback probe, run by QA on a never-input desktop.
use harbor_music_playback::{Playback,PlaybackStatus};
use harbor_online_music::{Cancel,Client,Config,stream::Entry};
use std::{path::PathBuf,time::{Duration,Instant}};
fn main(){
    let a=std::env::args().skip(1).collect::<Vec<_>>();
    let r=(||->Result<serde_json::Value,Box<dyn std::error::Error>>{
        if a.len()<4{return Err("config entry report operation required".into());}
        let c=Client::new(Config::load(&PathBuf::from(&a[0]))?)?;
        let path=PathBuf::from(&a[1]);let e=Entry::load(&path)?;
        let report=PathBuf::from(&a[2]);let op=&a[3];let cancel=Cancel::default();
        let prepared=c.open_stream(&e,&path,&cancel)?;
        let source=prepared.source.clone();
        let mut player=Playback::new()?;player.open_stream(prepared.source)?;
        let start=Instant::now();let mut first=None;let mut snapshots=Vec::new();let mut ended=false;
        while start.elapsed()<Duration::from_secs(18){
            let event=player.poll()?;
            if player.status()==PlaybackStatus::Ready{player.play()?;}
            let position=player.position_ms();let stats=source.stats();
            let current=serde_json::json!({"elapsed_ms":start.elapsed().as_millis(),"status":format!("{:?}",player.status()),"position_ms":position,"range":stats,"event":event.map(|e|format!("{:?}",e.kind))});
            if player.status()==PlaybackStatus::Playing&&position.unwrap_or(0)>100&&first.is_none(){first=Some(current.clone());}
            if snapshots.len()<500{snapshots.push(current);}
            let value=serde_json::json!({"first_playing":first,"snapshots":snapshots});
            let tmp=report.with_extension("tmp");std::fs::write(&tmp,serde_json::to_vec_pretty(&value)?)?;std::fs::rename(tmp,&report)?;
            if first.is_some()&&op=="start"{break;}
            if first.is_some()&&op=="cancel"{source.cancel();break;}
            if player.status()==PlaybackStatus::Failed {return Err("Media Foundation failed; inspect report".into());}
            if player.status()==PlaybackStatus::Ended{ended=true;break;}
            std::thread::sleep(Duration::from_millis(30));
        }
        let at_close=source.stats();let before=Instant::now();player.close();drop(player);
        if first.is_none(){return Err("no actual Media Foundation progress".into());}
        Ok(serde_json::json!({"first_playing":first,"at_close":at_close,"ended":ended,"close_ms":before.elapsed().as_millis(),"closed_cancelled":source.stats().cancelled,"operation":op}))
    })();
    match r{Ok(v)=>println!("{}",serde_json::json!({"ok":true,"value":v})),Err(e)=>{println!("{}",serde_json::json!({"ok":false,"error":e.to_string()}));std::process::exit(1);}}
}
