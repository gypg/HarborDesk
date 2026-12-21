//! Private QA CLI for the production native session reader and loopback service.
use harbor_browser_pin::{bridge::Server, sessions::{self, Binding}};
use std::{path::PathBuf, time::{Duration,Instant}};
fn main()->Result<(),String>{
    let args:Vec<_>=std::env::args().skip(1).collect();
    match args.as_slice(){
        [command,file] if command=="parse-chromium"=>{
            let data=std::fs::read(file).map_err(|e|e.to_string())?;
            println!("{}",serde_json::to_string(&sessions::parse_chromium(&data)?).map_err(|e|e.to_string())?);
            Ok(())
        }
        [command,file] if command=="parse-firefox"=>{
            let data=std::fs::read(file).map_err(|e|e.to_string())?;
            println!("{}",serde_json::to_string(&sessions::parse_firefox(&data)?).map_err(|e|e.to_string())?);
            Ok(())
        }
        [command,encoded] if command=="inspect"=>{
            let binding:Binding=serde_json::from_str(encoded).map_err(|e|e.to_string())?;
            println!("{}",serde_json::to_string(&sessions::read_native(&binding)).map_err(|e|e.to_string())?);
            Ok(())
        }
        [command,root,stop] if command=="serve"=>{
            let root=PathBuf::from(root);let stop=PathBuf::from(stop);
            if stop.exists(){return Err("Service stop file must be new".into());}
            let _server=Server::start(&root)?;
            println!("production browser-session service ready");
            let deadline=Instant::now()+Duration::from_secs(180);
            while !stop.is_file(){if Instant::now()>=deadline{return Err("Controlled session service deadline".into());}std::thread::sleep(Duration::from_millis(30));}
            Ok(())
        }
        _=>Err("browser51 parse-chromium FILE | parse-firefox FILE | inspect BINDING_JSON | serve NEW_ROOT NEW_STOP_FILE".into())
    }
}
