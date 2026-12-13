//! Explicit owned-session management. Responses never contain account secrets.
use harbor_online_music::{credentials::Vault,Code};
use std::path::Path;
fn main(){
    let a=std::env::args().skip(1).collect::<Vec<_>>();
    let r=(||->Result<serde_json::Value,Box<dyn std::error::Error>>{
        if a.len()<2{return Err("vault root and operation required".into());}
        let root=Path::new(&a[0]);if !root.is_absolute(){return Err("absolute vault root required".into());}
        let vault=Vault::open(root)?;
        match a[1].as_str(){
            "import"=>Ok(serde_json::json!({"epoch":vault.import(Path::new(a.get(2).ok_or("import file required")?))?})),
            "clear"=>Ok(serde_json::json!({"epoch":vault.clear()?})),
            "status"=>match vault.load(a.get(2).ok_or("provider required")?){
                Ok((epoch,s))=>Ok(serde_json::json!({"epoch":epoch,"provider":s.provider,"subject":s.subject,"expires_at":s.expires_at})),
                Err(e) if e.code==Code::Unauthorized=>Ok(serde_json::json!({"epoch":vault.epoch()?,"signed_in":false})),
                Err(e)=>Err(e.into()),
            },
            _=>Err("unknown operation".into()),
        }
    })();
    match r{
        Ok(v)=>println!("{}",serde_json::json!({"ok":true,"value":v})),
        Err(e)=>{let detail=e.downcast_ref::<harbor_online_music::Error>().and_then(|e|serde_json::to_value(e).ok());println!("{}",serde_json::json!({"ok":false,"error":e.to_string(),"detail":detail}));std::process::exit(1);}
    }
}
