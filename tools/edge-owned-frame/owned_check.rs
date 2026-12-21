//! Only the exported diagnostic snapshot includes this module.
use super::*;
use crate::{marker, owned_frame as probe};

unsafe fn shape(h: HWND,v: View) -> Result<(),String> {
    let parts=with(|u|edge_host::parts(v,&u.scene)).ok_or("fixture_state_missing")?;
    let mut region=0;
    for [l,t,r,b,d] in parts {
        let next=CreateRoundRectRgn(l,t,r,b,d,d);
        if next==0 {if region!=0 {DeleteObject(region);}return Err("fixture_region_create_failed".into());}
        if region==0 {region=next;} else {
            let combined=CombineRgn(region,region,next,RGN_OR);DeleteObject(next);
            if combined==0 {DeleteObject(region);return Err("fixture_region_combine_failed".into());}
        }
    }
    if SetWindowRgn(h,region,0)==0 {DeleteObject(region);return Err("fixture_region_set_failed".into());}
    Ok(())
}
unsafe fn draw(v: View,submit: bool) -> Result<(),String> {
    live_paint(v,submit).ok_or("real_dock_live_renderer_unavailable")?
}
unsafe fn point_hits(h: HWND,r: marker::Rect) -> bool {
    let mut origin=POINT{x:0,y:0};
    if ClientToScreen(h,&mut origin)==0 {return false;}
    for y in r.0[1]..r.0[3] {for x in r.0[0]..r.0[2] {
        if WindowFromPoint(POINT{x:origin.x+x,y:origin.y+y})!=h {return false;}
    }} true
}
pub(super) unsafe fn check(h: HWND) -> Result<(),String> {
    probe::boundary("initial_window_hidden",IsWindowVisible(h)==0)?;
    let menu=GetMenu(h);
    if SetMenu(h,0)==0 {return Err("fixture_detach_menu_failed".into());}
    // The menu was created by this same instance. Detachment transfers no ownership.
    if menu!=0 {DestroyMenu(menu);}
    SetWindowLongPtrW(h,GWL_STYLE,WS_POPUP as isize);
    for dpi in [72,96,120,144,192] {
        let w=860*dpi/96;let ht=144*dpi/96;
        if SetWindowPos(h,0,40,40,w,ht,SWP_NOACTIVATE|SWP_NOZORDER|SWP_FRAMECHANGED)==0 {return Err("fixture_size_failed".into());}
        let v=View::strip(w,ht);
        if v.dpi!=dpi as u32 {return Err("fixture_scale_rounding_differed".into());}
        for pose in [Pose::Rest,Pose::Hover,Pose::Return] {
            with(|u|{u.scene=recording(pose);u.mode=Mode::Liquid;u.back=Backdrop::Harbor;});
            shape(h,v)?;
            draw(v,false)?;
            draw(v,true)?;
        }
    }
    let v=View::strip(860,144);
    SetWindowPos(h,0,40,40,860,144,SWP_NOACTIVATE|SWP_NOZORDER);
    with(|u|u.scene=recording(Pose::Rest));shape(h,v)?;
    probe::boundary("hidden_window_has_no_screen_hit_proof",!point_hits(h,marker::layout(v.w,v.h,v.oy,v.dpi)?[0]))?;
    let stamp=probe::begin(h,v)?;
    probe::boundary("same_geometry_positive",probe::unchanged(&stamp,v))?;
    SetWindowPos(h,0,41,40,0,0,SWP_NOSIZE|SWP_NOACTIVATE|SWP_NOZORDER);
    probe::boundary("one_pixel_in_flight_move_rejected",!probe::unchanged(&stamp,v))?;
    SetWindowPos(h,0,40,40,0,0,SWP_NOSIZE|SWP_NOACTIVATE|SWP_NOZORDER);
    let boxes=marker::layout(v.w,v.h,v.oy,v.dpi)?;
    let region=CreateRectRgn(0,0,0,0);let hole=CreateRectRgn(boxes[0].0[0]+20,boxes[0].0[1]+4,boxes[0].0[0]+21,boxes[0].0[1]+5);
    if region==0 || hole==0 {if region!=0 {DeleteObject(region);}if hole!=0 {DeleteObject(hole);}return Err("fixture_hole_allocation_failed".into());}
    GetWindowRgn(h,region);CombineRgn(region,region,hole,RGN_DIFF);DeleteObject(hole);
    if SetWindowRgn(h,region,0)==0 {DeleteObject(region);return Err("fixture_hole_set_failed".into());}
    probe::boundary("one_pixel_region_hole_stops_before_copy",probe::begin(h,v).is_err())?;
    shape(h,v)?;
    probe::boundary("invalid_hwnd_stops_before_copy",probe::begin(0,v).is_err())?;
    let short=View::strip(160,30);
    probe::boundary("outside_client_stops_before_copy",probe::begin(h,short).is_err())?;
    // A private desktop may show these OWN windows without changing the input desktop.
    // This checks USER32 hit ownership only. No desktop pixels are read.
    ShowWindow(h,SW_SHOWNOACTIVATE);
    let visible_hit=point_hits(h,boxes[0]) && point_hits(h,boxes[1]);
    probe::boundary("private_visible_own_window_hits",visible_hit)?;
    let mut origin=POINT{x:0,y:0};ClientToScreen(h,&mut origin);
    // STATIC is excluded by WindowFromPoint's documented search. Register an
    // ordinary own class so this negative exercises a real separate HWND hit.
    let name=wide("HarborOwnedFrame.OcclusionFixture.v1");let inst=GetModuleHandleW(null());
    let wc=WNDCLASSW{lpfnWndProc:Some(DefWindowProcW),hInstance:inst,lpszClassName:name.as_ptr(),..zeroed()};
    if RegisterClassW(&wc)==0 {return Err("owned_cover_class_failed".into());}
    let cover=CreateWindowExW(WS_EX_NOACTIVATE,name.as_ptr(),wide("").as_ptr(),WS_POPUP,
        origin.x+boxes[0].0[0]+20,origin.y+boxes[0].0[1]+4,1,1,h,0,GetModuleHandleW(null()),null());
    if cover==0 {UnregisterClassW(name.as_ptr(),inst);return Err("owned_cover_creation_failed".into());}
    let covered=(|| {
        ShowWindow(cover,SW_SHOWNOACTIVATE);
        SetWindowPos(cover,HWND_TOP,0,0,0,0,SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE);
        probe::boundary("separate_owned_hwnd_cover_rejects_screen_source",!point_hits(h,boxes[0]))
    })();
    DestroyWindow(cover);UnregisterClassW(name.as_ptr(),inst);covered?;
    probe::boundary("own_hit_returns_after_cover_close",point_hits(h,boxes[0]))?;
    ShowWindow(h,SW_HIDE);
    probe::boundary("fixture_finishes_hidden",IsWindowVisible(h)==0)?;
    Ok(())
}
