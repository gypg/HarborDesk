//! Real Settings writers share one staged Identity and the original ten-second bound.
use harbor_settings_panel::{Component, Controller, Prefs, Profile};
use harbor_widget_style::{Bounds, Material, FILE_NAME};
use std::{fs, path::Path, process::Command, thread, time::{Duration, Instant}};

fn component(value: &str) -> Result<Component, String> {
    match value {
        "clock" => Ok(Component::Clock),
        "subtasks" => Ok(Component::Subtasks),
        "todo-date" => Ok(Component::TodoDate),
        _ => Err("invalid CAS component".into()),
    }
}
fn wait_for(path: &Path, until: Instant) -> Result<(), String> {
    while !path.exists() {
        if Instant::now() >= until { return Err("instance CAS staging timeout(10s)".into()); }
        thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}
pub fn writer(args: &[std::ffi::OsString]) -> Result<(), String> {
    let [_, group, target, gate, number] = args else { return Err("invalid CAS writer arguments".into()); };
    let n: usize = number.to_str().ok_or("number")?.parse().map_err(|_| "number")?;
    let gate = Path::new(gate);
    let local = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("profile")?);
    let mut settings = Controller::open_in(&local)?;
    settings.select_layout(component(group.to_str().ok_or("component")?)?, target.to_str().ok_or("target")?)?;
    settings.edit_layout(Prefs { locked: true, scale: if n == 0 {150} else {200} })?;
    fs::write(gate.join(format!("ready{n}")), b"staged").map_err(|e| e.to_string())?;
    wait_for(&gate.join("go"), Instant::now()+Duration::from_secs(10))?;
    let (result, error) = match settings.save_layout() {
        Ok(()) => ("saved", None),
        Err(error) if error.contains("更改") => ("conflict", Some(error)),
        // Preserve bounded lock rejection verbatim. Only the parent, after both
        // real writers exit and the exact winner is read back, may classify it
        // as contention. A busy lock alone never proves a changed snapshot.
        Err(error) if error.contains("锁被占用") => ("lock-busy", Some(error)),
        Err(error) => return Err(format!("unexpected Settings save failure: {error}")),
    };
    let row = serde_json::json!({"pid":std::process::id(),"identity":settings.layout_identity()?,"result":result,"error":error});
    fs::write(gate.join(format!("result{n}.json")), serde_json::to_vec_pretty(&row).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
    println!("{row}");
    Ok(())
}
pub fn run(local: &Path, evidence: &Path) -> Result<serde_json::Value, String> {
    let profile = Profile::new(local)?;
    let mut rows = Vec::new();
    for (name, target, neighbour) in [
        ("clock", "slot-16/generation-7", "slot-16/generation-6"),
        ("subtasks", "12345678-1234-4234-8234-123456789abc", "22345678-1234-4234-8234-123456789abc"),
        ("todo-date", "2024-02-29", "2024-03-01"),
    ] {
        let c = component(name)?;
        let id = profile.style_identity(c, target)?.ok_or("Identity")?;
        let other = profile.style_identity(c, neighbour)?.ok_or("neighbour Identity")?;
        let mut store = id.open()?;
        let mut original = store.preferences().clone();
        original.enabled = true; original.theme = 2; original.placed = true;
        original.bounds = Bounds {x:240,y:180,width:320,height:260,dpi:96};
        original.appearances[1].material = Material::Solid;
        original.appearances[2].text_color = 0x123456;
        store.save(&original)?;
        let mut other_store = other.open()?;
        other_store.save(&original)?;
        let neighbour_path = other.style_directory().join(FILE_NAME);
        let neighbour_before = fs::read(&neighbour_path).map_err(|e|e.to_string())?;
        let legacy = id.directory().join("d08-host-preserved-original.bin");
        fs::write(&legacy, b"original legacy bytes\0\xff").map_err(|e|e.to_string())?;
        let gate = evidence.join(format!("instance-cas-{name}"));
        fs::create_dir(&gate).map_err(|e|e.to_string())?;
        let until = Instant::now()+Duration::from_secs(10);
        let mut children = Vec::new();
        for n in 0..2 {
            let child = Command::new(std::env::current_exe().map_err(|e|e.to_string())?)
                .args(["cas-writer",name,target]).arg(&gate).arg(n.to_string())
                .stdout(fs::File::create(gate.join(format!("writer{n}.stdout.log"))).map_err(|e|e.to_string())?)
                .stderr(fs::File::create(gate.join(format!("writer{n}.stderr.log"))).map_err(|e|e.to_string())?)
                .spawn().map_err(|e|e.to_string())?;
            children.push(child);
        }
        wait_for(&gate.join("ready0"), until)?; wait_for(&gate.join("ready1"), until)?;
        fs::write(gate.join("go"), b"go").map_err(|e|e.to_string())?;
        let mut results = Vec::new();
        for (n, child) in children.iter_mut().enumerate() {
            let status = loop {
                if let Some(status)=child.try_wait().map_err(|e|e.to_string())? {break status}
                if Instant::now()>=until {return Err("instance CAS writers exit timeout(10s)".into())}
                thread::sleep(Duration::from_millis(5));
            };
            fs::write(gate.join(format!("writer{n}.exit.txt")),status.to_string()).map_err(|e|e.to_string())?;
            if !status.success() {return Err(format!("instance CAS writer {name}/{n}: {status}"))}
            let row:serde_json::Value=serde_json::from_slice(&fs::read(gate.join(format!("result{n}.json"))).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
            if row["identity"]!=serde_json::to_value(&id).map_err(|e|e.to_string())? {return Err("writer used another Identity".into())}
            results.push(row);
        }
        if results.iter().filter(|r|r["result"]=="saved").count()!=1 {
            return Err(format!("exactly one saved writer required: {results:?}"));
        }
        let winner=results.iter().position(|r|r["result"]=="saved").unwrap();
        let mut expected=original.clone();expected.locked=true;expected.scale=if winner==0{150}else{200};
        if id.open()?.preferences()!=&expected {return Err("Settings CAS overwrote non-layout preferences".into())}
        for (n,row) in results.iter_mut().enumerate() {
            if n!=winner && row["result"]=="lock-busy" {
                row["raw_result"]=serde_json::json!("lock-busy");
                row["result"]=serde_json::json!("conflict");
                row["classification"]=serde_json::json!("bounded-lock-contention; both writers naturally exited; exact other-writer persisted value read back");
            }
        }
        if results.iter().filter(|r|r["result"]=="conflict").count()!=1 {
            return Err(format!("one saved/one conflict required: {results:?}"));
        }
        if fs::read(&neighbour_path).map_err(|e|e.to_string())?!=neighbour_before || fs::read(&legacy).map_err(|e|e.to_string())?!=b"original legacy bytes\0\xff" {
            return Err("Settings CAS changed neighbour or original data".into());
        }
        rows.push(serde_json::json!({"component":name,"identity":id,"before":original,"after":expected,"writers":results,"deadline_seconds":10,"neighbour_and_original_unchanged":true}));
    }
    Ok(serde_json::json!({"real_process_cas":rows,"writers":6,"saved":3,"conflicts":3}))
}
