//! Same .26 HWND, clipping, renderer, D2D target and swapchain; scripted diagnostic input only.
use super::*;
use crate::{correlation as probe, marker};

unsafe fn shape(h: HWND, v: View) -> Result<(), String> {
    let parts=with(|u|edge_host::parts(v,&u.scene)).ok_or("fixture_state_missing")?;
    let mut region=0;
    for [l,t,r,b,d] in parts {
        let next=CreateRoundRectRgn(l,t,r,b,d,d);
        if next==0 {if region!=0 {DeleteObject(region);}return Err("fixture_region_create_failed".into());}
        if region==0 {region=next;} else {
            let result=CombineRgn(region,region,next,RGN_OR);DeleteObject(next);
            if result==0 {DeleteObject(region);return Err("fixture_region_combine_failed".into());}
        }
    }
    if SetWindowRgn(h,region,0)==0 {DeleteObject(region);return Err("fixture_region_set_failed".into());}
    Ok(())
}
pub(super) unsafe fn check(h: HWND) -> Result<(),String> {
    probe::boundary("initial_window_hidden",IsWindowVisible(h)==0)?;
    let menu=GetMenu(h);
    if SetMenu(h,0)==0 {return Err("fixture_detach_menu_failed".into());}
    if menu!=0 {DestroyMenu(menu);}
    SetWindowLongPtrW(h,GWL_STYLE,WS_POPUP as isize);
    // Current input desktop. APPWINDOW matches the successful owned-window capture path.
    SetWindowLongPtrW(h,GWL_EXSTYLE,(WS_EX_NOACTIVATE|WS_EX_APPWINDOW) as isize);
    let mut work:RECT=zeroed();
    if SystemParametersInfoW(SPI_GETWORKAREA,0,(&mut work as *mut RECT).cast(),0)==0 {
        return Err("work_area_query_failed".into());
    }
    let x=(work.right-860-24).max(work.left);let y=(work.bottom-144-24).max(work.top);
    if SetWindowPos(h,HWND_BOTTOM,x,y,860,144,SWP_NOACTIVATE|SWP_FRAMECHANGED)==0 {
        return Err("fixture_size_failed".into());
    }
    let v=View::strip(860,144);
    marker::layout(v.w,v.h,v.oy,v.dpi)?;
    with(|u|{u.scene=recording(Pose::Rest);u.mode=Mode::Liquid;u.back=Backdrop::Harbor;});
    shape(h,v)?;
    ShowWindow(h,SW_SHOWNOACTIVATE);
    ValidateRect(h,null());
    // Prime the same real swapchain before capture can observe this HWND.
    probe::phase("still_a",None);
    live_paint(v,true).ok_or("real_dock_live_renderer_unavailable")??;
    probe::publish(h,v)?;
    let result=(|| {
        probe::wait_go()?;
        let primed_until=Instant::now()+std::time::Duration::from_millis(180);
        while Instant::now()<primed_until {
            if probe::wait_stop(10) {return Err("stopped_during_primed_frame".into());}
        }
        // A unique attempt always denotes a real draw. Two intentional duplicate-marker
        // submissions must remain ambiguous to a reader that only sees the WGC token.
        for (phase, count) in [("still_a",7),("changing",12),("still_b",8),("duplicate_marker",2),("recovered",6)] {
            probe::phase(phase,if phase=="duplicate_marker" {Some(0x70000001)} else {None});
            for i in 0..count {
                with(|u| u.scene=recording(if phase=="changing" && i%2==0 {Pose::Hover} else {Pose::Rest}));
                shape(h,v)?;
                live_paint(v,true).ok_or("real_dock_live_renderer_unavailable")??;
                let until=Instant::now()+std::time::Duration::from_millis(140);
                while Instant::now()<until {
                    if probe::wait_stop(10) {return Err("stopped_during_submissions".into());}
                    let mut m:MSG=zeroed();
                    while PeekMessageW(&mut m,0,0,0,PM_REMOVE)!=0 {
                        // WM_PAINT from shape/show is drained; every draw under test is explicit.
                        if m.hwnd==h && m.message==WM_PAINT {ValidateRect(h,null());continue;}
                        if m.message==WM_QUIT {return Err("unexpected_quit".into());}
                        TranslateMessage(&m);DispatchMessageW(&m);
                    }
                }
            }
        }
        probe::completed();
        let start=Instant::now();
        while !probe::wait_stop(20) {
            if start.elapsed().as_secs()>=4 {return Err("observer_stop_timeout".into());}
        }
        Ok(())
    })();
    RemovePropW(h,wide("HarborDock.Correlation.Nonce.v1").as_ptr());
    ShowWindow(h,SW_HIDE);
    result
}
