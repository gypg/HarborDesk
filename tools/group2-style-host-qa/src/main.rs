//! Calls the actual proposed Dock action and child bridge with real production windows.
#[path="../../../crates/dock-preview/src/widget_monitor.rs"]
mod widget_monitor;
#[path="dock_actions.rs"]
mod actions;
mod instance_cas;
mod chrome {pub fn wide(t:&str)->Vec<u16>{t.encode_utf16().chain([0]).collect()}}
mod edge {pub fn launch(_:bool)->Result<(),String>{Err("unused non-widget action".into())}pub fn open_history()->Result<(),String>{Err("unused non-widget action".into())}pub fn open_slot(_:usize)->Result<(),String>{Err("unused non-widget action".into())}}
use harbor_settings_panel::{host,Component,Controller,Prefs};
use std::{path::PathBuf,time::{Instant,Duration},thread};
fn need(ok:bool,s:&str)->Result<(),String>{if ok{Ok(())}else{Err(s.into())}}
fn wait_dock(child:&mut std::process::Child)->Result<isize,String>{
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    unsafe extern "system" fn found(h:isize,data:isize)->i32{
        let row=&mut *(data as *mut (u32,isize));let mut pid=0;GetWindowThreadProcessId(h,&mut pid);
        let mut name=[0u16;128];let n=GetClassNameW(h,name.as_mut_ptr(),128);
        if pid==row.0 && String::from_utf16_lossy(&name[..n.max(0) as usize])=="HarborDesk.IndependentDock.Interactive"{row.1=h;return 0}1
    }
    let until=Instant::now()+Duration::from_secs(10);
    loop{let mut row=(child.id(),0);unsafe{EnumWindows(Some(found),&mut row as *mut _ as isize);}
        if row.1!=0{return Ok(row.1)}if let Some(code)=child.try_wait().map_err(|e|e.to_string())?{return Err(format!("Dock early exit {code}"))}
        need(Instant::now()<until,"actual Dock window ready timeout(10s)")?;thread::sleep(Duration::from_millis(5));
    }
}
fn dock_message(hwnd:isize,msg:u32,w:usize)->Result<(),String>{
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let mut result=0;need(unsafe{SendMessageTimeoutW(hwnd,msg,w,0,SMTO_ABORTIFHUNG|SMTO_BLOCK,10_000,&mut result)}!=0,"actual Dock message timeout(10s)")
}
fn wait_exit(child:&mut std::process::Child)->Result<(),String>{
    let until=Instant::now()+Duration::from_secs(10);loop{if let Some(code)=child.try_wait().map_err(|e|e.to_string())?{return need(code.success(),"actual Dock exit was not zero")}
        need(Instant::now()<until,"actual Dock natural exit timeout(10s)")?;thread::sleep(Duration::from_millis(5));}
}
fn run()->Result<(),String>{
    let args:Vec<_>=std::env::args_os().skip(1).collect();
    if let Some(result)=widget_monitor::entry(&args){return result}
    if args.first().is_some_and(|a|a=="cas-writer"){return instance_cas::writer(&args)}
    let [mode,output]=args.as_slice() else{return Err("usage: host-qa actions|restore|clock|settings|contract|dock|cas|instances ABS_OUTPUT".into())};
    let output=PathBuf::from(output);let local=PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("profile missing")?);
    let mut frames=Vec::new();
    if mode=="actions" {
        for (action,component) in [(actions::Action::Pomodoro,Component::Pomodoro),(actions::Action::Almanac,Component::Almanac),(actions::Action::Moments,Component::Moments),(actions::Action::Clock,Component::Clock)] {
            eprintln!("action start {component:?}");
            actions::execute(0,action,None,None)?;
            eprintln!("action ready {component:?}");
            let mut c=Controller::open_in(&local)?;c.select_layout(component,"")?;
            let identity=c.layout_identity()?.ok_or("missing unified identity")?;
            let before=host::request(&local,&identity,host::Operation::Snapshot)?.ok_or("Dock action child not monitored")?;
            need(before.pid!=std::process::id(),"component is not a real child")?;
            c.edit_layout(Prefs{locked:true,scale:150})?;c.save_layout()?;
            let actual=host::request(&local,&identity,host::Operation::Snapshot)?.ok_or("saved window absent")?;
            need(actual.monitor.applied.scale==150 && actual.monitor.applied.locked,"settings did not apply to native child")?;
            need(actual.monitor.persisted.as_ref()==Some(&actual.monitor.applied),"applied/persisted mismatch")?;
            need(c.layout().notice.contains("已读取并应用"),"settings notification did not report actual apply")?;
            frames.push(serde_json::to_value(actual).map_err(|e|e.to_string())?);
        }
        widget_monitor::shutdown()?;
        eprintln!("actions shutdown complete");
        need(widget_monitor::snapshot()?.is_empty(),"child retained after natural shutdown")?;
        let count=widget_monitor::restore_enabled()?;
        need(count==4,"enabled instances were not restored")?;
        let restored=widget_monitor::snapshot()?;need(restored.len()==4,"restored window count mismatch")?;
        for f in &restored {need(f.monitor.applied.scale==150 && f.monitor.applied.locked,"restart lost settings")?;}
        frames.push(serde_json::to_value(restored).map_err(|e|e.to_string())?);
        widget_monitor::shutdown()?;
    }else if mode=="restore" {
        let mut c=Controller::open_in(&local)?;c.select_layout(Component::Pomodoro,"")?;
        let id=c.layout_identity()?.unwrap();let mut store=id.open()?;let mut p=store.preferences().clone();p.enabled=true;p.scale=150;store.save(&p)?;
        let n=widget_monitor::restore_enabled()?;need(n==1,"default restore did not select enabled only")?;
        let f=host::request(&local,&id,host::Operation::Snapshot)?.ok_or("restored child missing")?;
        frames.push(serde_json::to_value(f).map_err(|e|e.to_string())?);
        let mut store=id.open()?;let mut p=store.preferences().clone();p.enabled=false;store.save(&p)?;
        let reply=host::request(&local,&id,host::Operation::Reload)?;
        need(reply.is_none(),"disabled HWND still monitored")?;
        let until=Instant::now()+Duration::from_secs(10);
        loop{if widget_monitor::snapshot()?.is_empty(){break}need(Instant::now()<until,"retired child exit timeout")?;thread::sleep(Duration::from_millis(5));}
        need(widget_monitor::restore_enabled()?==0,"disabled instance reopened")?;
        widget_monitor::shutdown()?;
    }else if mode=="clock" {
        use harbor_clock_widget::instances::{Registry,Life};
        use harbor_widget_style::{runtime::Identity,Kind};
        let root=local.join("HarborDesk/Clock");let mut registry=Registry::default();
        for _ in 1..16{registry.create()?;}registry.pause_all();registry.slots[15].generation=7;registry.slots[14].life=Life::Closed;
        std::fs::create_dir_all(&root).map_err(|e|e.to_string())?;
        let registry_bytes=serde_json::to_vec_pretty(&registry).map_err(|e|e.to_string())?;
        std::fs::write(root.join("clock-instances-v1.json"),&registry_bytes).map_err(|e|e.to_string())?;
        let mut ids=Vec::new();
        for i in 0..16{
            let id=Identity::new(&registry.directory(&root,i),Kind::Clock,"primary")?;
            let mut store=id.open()?;let mut p=store.preferences().clone();p.enabled=i==1||i==14||i==15;store.save(&p)?;ids.push(id);
        }
        let old=Identity::new(&root.join("instances/slot-16/generation-6"),Kind::Clock,"primary")?;
        let mut store=old.open()?;let mut p=store.preferences().clone();p.enabled=true;store.save(&p)?;
        let old_bytes=std::fs::read(old.style_directory().join(harbor_widget_style::FILE_NAME)).map_err(|e|e.to_string())?;
        need(widget_monitor::restore_enabled()?==1,"clock group was not restored")?;
        let f=widget_monitor::snapshot()?;need(f.len()==2,"disabled/closed/old generation clock resurrected")?;
        need(f.iter().all(|f|f.monitor.identity==ids[1]||f.monitor.identity==ids[15]),"clock wrong slot/generation")?;
        let mut c=Controller::open_in(&local)?;c.select_layout(Component::Clock,"slot-16/generation-7")?;
        c.edit_layout(Prefs{locked:true,scale:150})?;c.save_layout()?;
        let applied=host::request(&local,&ids[15],host::Operation::Snapshot)?.ok_or("clock slot16 missing")?;
        need(applied.monitor.applied.locked && applied.monitor.applied.scale==150,"exact slot reload lost")?;
        let neighbour=host::request(&local,&ids[1],host::Operation::Snapshot)?.ok_or("clock neighbour missing")?;
        need(neighbour.monitor.applied.scale==100 && !neighbour.monitor.applied.locked,"clock neighbour modified")?;
        frames.push(serde_json::to_value(f).map_err(|e|e.to_string())?);frames.push(serde_json::to_value(applied).map_err(|e|e.to_string())?);
        widget_monitor::shutdown()?;
        need(std::fs::read(root.join("clock-instances-v1.json")).map_err(|e|e.to_string())?==registry_bytes,"SHUTDOWN rewrote clock slot life/generation")?;
        need(std::fs::read(old.style_directory().join(harbor_widget_style::FILE_NAME)).map_err(|e|e.to_string())?==old_bytes,"retired generation changed")?;
        for id in [&ids[1],&ids[15]]{let mut store=id.open()?;let mut p=store.preferences().clone();p.enabled=false;store.save(&p)?;}
        need(widget_monitor::restore_enabled()?==0,"disabled clock restored after shutdown")?;
        need(widget_monitor::snapshot()?.is_empty(),"disabled clock HWND present")?;
        widget_monitor::shutdown()?;
    }else if mode=="contract" {
        actions::execute(0,actions::Action::Pomodoro,None,None)?;
        let id=Controller::open_in(&local)?.local_app_data().to_owned();
        let profile=harbor_settings_panel::Profile::new(&id)?;
        let identity=profile.style_identity(Component::Pomodoro,"")?.unwrap();
        let frame=host::request(&local,&identity,host::Operation::Snapshot)?.ok_or("real child frame absent")?;
        widget_monitor::validate_frame(&frame)?;
        let mut wrong=frame.clone();wrong.pid=std::process::id();need(widget_monitor::validate_frame(&wrong).is_err(),"foreign PID accepted")?;
        wrong=frame.clone();wrong.token="0".repeat(64);need(widget_monitor::validate_frame(&wrong).is_err(),"wrong token accepted")?;
        wrong=frame.clone();wrong.hwnd=0;need(widget_monitor::validate_frame(&wrong).is_err(),"dead HWND accepted")?;
        wrong=frame.clone();wrong.monitor.identity=profile.style_identity(Component::Almanac,"")?.unwrap();need(widget_monitor::validate_frame(&wrong).is_err(),"foreign Identity accepted")?;
        let endpoint:host::Endpoint=serde_json::from_slice(&std::fs::read(host::endpoint_path(&local)).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
        let mut stream=std::net::TcpStream::connect(endpoint.address).map_err(|e|e.to_string())?;
        stream.set_read_timeout(Some(Duration::from_secs(10))).map_err(|e|e.to_string())?;
        host::write_packet(&mut stream,&host::Request{protocol:host::PROTOCOL,token:"0".repeat(64),identity:identity.clone(),operation:host::Operation::Close})?;
        let reply:host::Reply=host::read_packet(&mut stream)?;need(reply.error.is_some(),"broker wrong token accepted")?;
        need(host::request(&local,&identity,host::Operation::Snapshot)?.is_some(),"invalid token closed real HWND")?;
        // Suspend only this owned child's UI thread, then exercise the actual
        // bounded reload bridge. Always resume before any assertion/cleanup.
        #[link(name="kernel32")] extern "system"{fn OpenThread(access:u32,inherit:i32,id:u32)->isize;fn SuspendThread(h:isize)->u32;fn ResumeThread(h:isize)->u32;fn CloseHandle(h:isize)->i32;}
        let tid=unsafe{windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(frame.hwnd,std::ptr::null_mut())};
        let handle=unsafe{OpenThread(0x0002,0,tid)};need(handle!=0,"open owned UI thread failed")?;
        let suspended=unsafe{SuspendThread(handle)};if suspended==u32::MAX{unsafe{CloseHandle(handle);}return Err("suspend owned UI thread failed".into())}
        let started=Instant::now();let hung=host::request(&local,&identity,host::Operation::Reload);let elapsed=started.elapsed();
        unsafe{ResumeThread(handle);CloseHandle(handle);}
        need(hung.is_err() && elapsed<Duration::from_secs(3),"hung UI reload was not rejected within bounded interval")?;
        frames.push(serde_json::json!({"owned_child":frame,"wrong_pid_rejected":true,"wrong_token_rejected":true,"dead_hwnd_rejected":true,"foreign_identity_rejected":true,"broker_wrong_token_rejected":true,"hung_ui_reload_error":hung.unwrap_err(),"hung_ui_elapsed_ms":elapsed.as_millis()}));
        widget_monitor::shutdown()?;
    }else if mode=="dock" {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        let exe=std::env::var_os("HARBOR_HOST_DOCK_EXE").ok_or("HARBOR_HOST_DOCK_EXE missing")?;
        let mut dock=std::process::Command::new(&exe).arg("--windowed").spawn().map_err(|e|e.to_string())?;
        let hwnd=wait_dock(&mut dock)?;dock_message(hwnd,WM_COMMAND,156)?;
        let mut c=Controller::open_in(&local)?;c.select_layout(Component::Pomodoro,"")?;let id=c.layout_identity()?.unwrap();
        let before=host::request(&local,&id,host::Operation::Snapshot)?.ok_or("actual Dock action child absent")?;
        c.edit_layout(Prefs{locked:true,scale:150})?;c.save_layout()?;
        let saved=host::request(&local,&id,host::Operation::Snapshot)?.ok_or("actual Dock child lost")?;
        need(saved.monitor.applied.scale==150 && saved.monitor.applied.locked,"actual Dock settings apply failed")?;
        dock_message(hwnd,WM_CLOSE,0)?;wait_exit(&mut dock)?;
        let mut dock=std::process::Command::new(&exe).arg("--windowed").spawn().map_err(|e|e.to_string())?;
        let hwnd=wait_dock(&mut dock)?;
        let restored=host::request(&local,&id,host::Operation::Snapshot)?.ok_or("actual default Dock restore absent")?;
        need(restored.pid!=before.pid && restored.monitor.applied.scale==150 && restored.monitor.applied.locked,"actual Dock restart did not restore exact instance")?;
        let mut store=id.open()?;let mut p=store.preferences().clone();p.enabled=false;store.save(&p)?;
        need(host::request(&local,&id,host::Operation::Reload)?.is_none(),"actual Dock disable did not retire HWND")?;
        dock_message(hwnd,WM_CLOSE,0)?;wait_exit(&mut dock)?;
        let mut dock=std::process::Command::new(&exe).arg("--windowed").spawn().map_err(|e|e.to_string())?;
        let hwnd=wait_dock(&mut dock)?;need(host::request(&local,&id,host::Operation::Snapshot)?.is_none(),"actual Dock resurrected disabled instance")?;
        dock_message(hwnd,WM_CLOSE,0)?;wait_exit(&mut dock)?;
        frames.push(serde_json::json!({"actual_root_executable":exe,"action":156,"before":before,"saved":saved,"restored":restored,"disabled_not_restored":true,"dock_runs_natural_zero":3}));
    }else if mode=="instances" {
        let todo=harbor_todo_core::Store::open(local.join("HarborDesk/Todo")).map_err(|e|e.to_string())?;
        let parent1=todo.create(harbor_todo_core::TaskFields::new("host parent one","",None,None).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
        let parent2=todo.create(harbor_todo_core::TaskFields::new("host parent two","",None,None).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
        let specs=[
            widget_monitor::Spec::new("almanac-date","2024-02-29"),
            widget_monitor::Spec::new("recurring","2024-02-29"),
            widget_monitor::Spec::new("subtasks",&parent1.id),
            widget_monitor::Spec::new("subtasks",&parent2.id),
            widget_monitor::Spec::new("todo",""),widget_monitor::Spec::new("todo-today",""),
            widget_monitor::Spec::new("todo-date","2024-02-29"),
        ];
        for spec in &specs {widget_monitor::launch(spec.clone())?;}
        let before=widget_monitor::snapshot()?;need(before.len()==7,"seven production instance windows required")?;
        let targets=[(Component::AlmanacDate,"2024-02-29"),(Component::TaskSeries,"2024-02-29"),
            (Component::Subtasks,parent1.id.as_str()),(Component::Subtasks,parent2.id.as_str()),
            (Component::TodoAll,""),(Component::TodoToday,""),(Component::TodoDate,"2024-02-29")];
        for (index,(component,target)) in targets.iter().enumerate(){
            let mut c=Controller::open_in(&local)?;c.select_layout(*component,target)?;let identity=c.layout_identity()?.unwrap();
            c.edit_layout(Prefs{locked:true,scale:150})?;c.save_layout()?;
            let actual=host::request(&local,&identity,host::Operation::Snapshot)?.ok_or("exact instance lost")?;
            need(actual.monitor.applied.scale==150 && actual.monitor.applied.locked && actual.monitor.persisted.as_ref()==Some(&actual.monitor.applied),"exact instance did not reload Settings")?;
            let all=widget_monitor::snapshot()?;
            for later in &specs[index+1..]{let id=later.identity(&local)?;let neighbour=all.iter().find(|f|f.monitor.identity==id).ok_or("neighbour missing")?;need(neighbour.monitor.applied.scale==100 && !neighbour.monitor.applied.locked,"Settings changed another instance")?;}
            frames.push(serde_json::to_value(actual).map_err(|e|e.to_string())?);
        }
        widget_monitor::shutdown()?;need(widget_monitor::restore_enabled()?==7,"seven enabled identities did not restore")?;
        need(widget_monitor::snapshot()?.len()==7,"restored instances missing")?;widget_monitor::shutdown()?;
        for spec in &specs{let mut store=spec.identity(&local)?.open()?;let mut p=store.preferences().clone();p.enabled=false;store.save(&p)?;}
        need(widget_monitor::restore_enabled()?==0,"disabled production instance resurrected")?;widget_monitor::shutdown()?;
    }else if mode=="cas" {
        frames.push(instance_cas::run(&local,output.parent().ok_or("output parent")?)?);
    }else if mode=="settings" {
        harbor_settings_panel::self_check()?;
        frames.push(serde_json::json!({"actual_native_controls":true,"all_components_scales":true,"settings_self_check":"passed"}));
    }else{return Err("unknown QA mode".into())}
    std::fs::write(output,serde_json::to_vec_pretty(&frames).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
    println!("PASS D08 host real Dock action/Child/settings/monitor/restore");Ok(())
}
fn main(){if let Err(error)=run(){eprintln!("D08 host failed: {error}");let _=widget_monitor::shutdown();std::process::exit(1)}}
