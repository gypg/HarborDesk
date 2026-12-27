//! Diagnostic-only own-swapchain instrumentation, never a screen capture.
use crate::{chrome::View, marker::{self, Rect}};
use std::{cell::RefCell, fs::{File, OpenOptions}, io::Write, mem::{size_of, zeroed}, path::Path, time::Instant};
use windows::{core::{Interface, IUnknown}, Win32::Graphics::{Direct2D::*, Direct2D::Common::*, Direct3D11::*, Dxgi::*}};
use windows_numerics::Matrix3x2;
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*}};

// The frozen manifest has no System_StationsAndDesktops feature. Keep it intact:
// these public USER32 exports use the documented pointer-sized handle ABI.
#[link(name="user32")]
extern "system" {
    fn GetUserObjectInformationW(h: isize,index: i32,info: *mut std::ffi::c_void,len: u32,needed: *mut u32) -> i32;
    fn OpenInputDesktop(flags: u32,inherit: i32,access: u32) -> isize;
    fn CloseDesktop(desktop: isize) -> i32;
}
const UOI_NAME: i32=2;

pub const IDENTITY: &str = "HarborDesk Dock 0.6.0-preview.26 DOCK-FRAME-ACTIVE diagnostic source=876345d1";
struct State { file: File, nonce: u64, next: u32, phase: &'static str, reuse: Option<u32>, count: u32, bytes: usize, write_ns: u128 }
thread_local! { static STATE: RefCell<Option<State>> = const { RefCell::new(None) }; }
#[derive(PartialEq, Eq)]
struct Geometry { window: [i32;4], client: [i32;4], dpi: u32, region: Vec<u8> }
pub struct Stamp {
    hwnd: isize, pub nonce: u64, pub sequence: u32, pub attempt: u32, pub phase: &'static str,
    pub present_begin_qpc: Option<i64>, pub present_end_qpc: Option<i64>, pub end_draw_return_qpc: i64, pub read_end_qpc: i64, pub boxes: [Rect;2], geometry: Geometry,
    pub prepare_ns: u128, pub draw_ns: u128, pub read_ns: u128, pub decoded: Option<(u64,u32)>,
    pub static_ok: bool, pub same_target: bool, pub same_geometry: bool,
}
fn row(text: &str) -> Result<(),String> {
    STATE.with(|s| {
        let mut b=s.borrow_mut(); let st=b.as_mut().ok_or("trace_not_initialized")?;
        let now=Instant::now();
        writeln!(st.file,"{text}").map_err(|_|"trace_write_failed")?;
        st.file.flush().map_err(|_|"trace_flush_failed")?;
        st.write_ns+=now.elapsed().as_nanos(); Ok(())
    })
}
unsafe fn geometry(hwnd: isize, boxes: &[Rect;2], expected: [i32;2]) -> Result<Geometry,String> {
    if IsWindow(hwnd)==0 {return Err("own_window_missing".into());}
    let mut pid=0;
    GetWindowThreadProcessId(hwnd,&mut pid);
    if pid!=std::process::id() {return Err("not_own_process".into());}
    let mut wr: RECT=zeroed(); let mut cr: RECT=zeroed(); let mut origin=POINT{x:0,y:0};
    if GetWindowRect(hwnd,&mut wr)==0 || GetClientRect(hwnd,&mut cr)==0 || ClientToScreen(hwnd,&mut origin)==0 {
        return Err("coordinate_query_failed".into());
    }
    if [cr.right,cr.bottom]!=expected || !boxes.iter().all(|r| r.inside(cr.right,cr.bottom)) {
        return Err("client_bounds_changed_or_outside".into());
    }
    let rgn=CreateRectRgn(0,0,0,0);
    if rgn==0 {return Err("region_allocation_failed".into());}
    let result=(|| {
        if GetWindowRgn(hwnd,rgn)<=1 {return Err("explicit_window_region_required".into());}
        for r in boxes {
            for y in r.0[1]..r.0[3] {for x in r.0[0]..r.0[2] {
                if PtInRegion(rgn,x+origin.x-wr.left,y+origin.y-wr.top)==0 {
                    return Err("marker_outside_window_region".into());
                }
            }}
        }
        let bytes=GetRegionData(rgn,0,std::ptr::null_mut());
        if bytes==0 || bytes>1024*1024 {return Err("region_data_unavailable".into());}
        // u32 allocation guarantees the RGNDATA header's alignment.
        let mut words=vec![0u32; (bytes as usize+3)/4];
        if GetRegionData(rgn,bytes,words.as_mut_ptr().cast())!=bytes {return Err("region_data_changed".into());}
        let region=std::slice::from_raw_parts(words.as_ptr().cast::<u8>(),bytes as usize).to_vec();
        Ok(Geometry {window:[wr.left,wr.top,wr.right,wr.bottom],
            client:[origin.x,origin.y,origin.x+cr.right,origin.y+cr.bottom],dpi:GetDpiForWindow(hwnd),region})
    })();
    DeleteObject(rgn); result
}
pub unsafe fn begin(hwnd: isize,v: View) -> Result<Stamp,String> {
    let started=Instant::now();
    let boxes=marker::layout(v.w,v.h,v.oy,v.dpi)?;
    let geometry=geometry(hwnd,&boxes,[v.w,v.h])?;
    let (nonce,sequence,attempt,phase)=STATE.with(|s| {
        let mut b=s.borrow_mut();let st=b.as_mut().ok_or("trace_not_initialized")?;
        st.next=st.next.checked_add(1).ok_or("sequence_exhausted")?;
        Ok::<_,String>((st.nonce,st.reuse.unwrap_or(st.next),st.next,st.phase))
    })?;
    Ok(Stamp {hwnd,nonce,sequence,attempt,phase,present_begin_qpc:None,present_end_qpc:None,end_draw_return_qpc:0,read_end_qpc:0,boxes,geometry,prepare_ns:started.elapsed().as_nanos(),
        draw_ns:0,read_ns:0,decoded:None,static_ok:false,same_target:false,same_geometry:false})
}
pub unsafe fn unchanged(stamp: &Stamp,v: View) -> bool {
    geometry(stamp.hwnd,&stamp.boxes,[v.w,v.h]).is_ok_and(|g|g==stamp.geometry)
}
pub unsafe fn draw(ctx: &ID2D1DeviceContext,brush: &ID2D1SolidColorBrush,stamp: &mut Stamp) {
    let started=Instant::now();
    ctx.SetDpi(96.,96.);
    ctx.SetTransform(&Matrix3x2 {M11:1.,M22:1.,..Default::default()});
    ctx.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
    for (r,col) in marker::fills(stamp.boxes[0],&marker::packet(stamp.nonce,stamp.sequence)).into_iter()
        .chain(marker::fills(stamp.boxes[1],&marker::CONTROL.to_be_bytes())) {
        brush.SetColor(&D2D1_COLOR_F {r:((col>>16)&255) as f32/255.,g:((col>>8)&255) as f32/255.,b:(col&255) as f32/255.,a:1.});
        ctx.FillRectangle(&D2D_RECT_F {left:r.0[0] as f32,top:r.0[1] as f32,right:r.0[2] as f32,bottom:r.0[3] as f32},brush);
    }
    ctx.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    stamp.draw_ns=started.elapsed().as_nanos();
}
unsafe fn cropped(dev: &ID3D11Device,src: &ID3D11Texture2D,r: Rect) -> Result<Vec<u32>,String> {
    let desc=D3D11_TEXTURE2D_DESC {Width:r.width() as u32,Height:r.height() as u32,MipLevels:1,ArraySize:1,
        Format:windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc:windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC{Count:1,Quality:0},
        Usage:D3D11_USAGE_STAGING,CPUAccessFlags:D3D11_CPU_ACCESS_READ.0 as u32,..Default::default()};
    let mut dst=None;
    dev.CreateTexture2D(&desc,None,Some(&mut dst)).map_err(|_|"own_staging_creation_failed")?;
    let dst=dst.ok_or("own_staging_missing")?;
    let context=dev.GetImmediateContext().map_err(|_|"own_context_missing")?;
    let region=D3D11_BOX {left:r.0[0] as u32,top:r.0[1] as u32,right:r.0[2] as u32,bottom:r.0[3] as u32,front:0,back:1};
    context.CopySubresourceRegion(&dst,0,0,0,0,src,0,Some(&region));
    let mut map=Default::default();
    context.Map(&dst,0,D3D11_MAP_READ,0,Some(&mut map)).map_err(|_|"own_crop_map_failed")?;
    let mut pixels=Vec::with_capacity((r.width()*r.height()) as usize);
    for y in 0..r.height() {
        let ptr=map.pData.cast::<u8>().add(y as usize*map.RowPitch as usize).cast::<u32>();
        pixels.extend_from_slice(std::slice::from_raw_parts(ptr,r.width() as usize));
    }
    context.Unmap(&dst,0);
    Ok(pixels)
}
pub unsafe fn read(stamp: &mut Stamp,ctx: &ID2D1DeviceContext,swap: &IDXGISwapChain1,dev: &ID3D11Device,v: View) -> Result<(),String> {
    let started=Instant::now();
    stamp.end_draw_return_qpc=qpc();
    let target=ctx.GetTarget().map_err(|_|"d2d_target_missing")?.cast::<ID2D1Bitmap1>().map_err(|_|"d2d_target_not_bitmap")?;
    let surface=target.GetSurface().map_err(|_|"target_surface_missing")?;
    let source: IDXGISurface=swap.GetBuffer(0).map_err(|_|"swap_buffer_missing")?;
    let a: IUnknown=surface.cast().map_err(|_|"target_identity_failed")?;
    let b: IUnknown=source.cast().map_err(|_|"swap_identity_failed")?;
    stamp.same_target=a.as_raw()==b.as_raw();
    if !stamp.same_target {return Err("target_is_not_swap_buffer".into());}
    let src: ID3D11Texture2D=source.cast().map_err(|_|"swap_texture_missing")?;
    let mut desc=Default::default();src.GetDesc(&mut desc);
    if desc.Width!=v.w as u32 || desc.Height!=v.h as u32 || desc.SampleDesc.Count!=1 {
        return Err("swap_dimensions_or_samples_differ".into());
    }
    // Both BEFORE and AFTER checks inspect only this process's HWND. No screen API is called.
    if geometry(stamp.hwnd,&stamp.boxes,[v.w,v.h])?!=stamp.geometry {return Err("geometry_changed_before_copy".into());}
    let dynamic=cropped(dev,&src,stamp.boxes[0])?;
    let fixed=cropped(dev,&src,stamp.boxes[1])?;
    stamp.decoded=Some(marker::identify(&dynamic)?);
    stamp.static_ok=marker::control(&fixed);
    stamp.same_geometry=geometry(stamp.hwnd,&stamp.boxes,[v.w,v.h])?==stamp.geometry;
    stamp.read_ns=started.elapsed().as_nanos();
    stamp.read_end_qpc=qpc();
    if stamp.decoded!=Some((stamp.nonce,stamp.sequence)) {return Err("stale_or_wrong_session_marker".into());}
    if !stamp.static_ok {return Err("static_control_changed".into());}
    if !stamp.same_geometry {return Err("geometry_changed_during_copy".into());}
    Ok(())
}
pub fn finish(stamp: Stamp,v: View,hr: Option<i32>) -> Result<(),String> {
    let (dn,ds)=stamp.decoded.ok_or("readback_not_decoded")?;
    row(&format!(concat!("{{\"kind\":\"submission\",\"source\":\"own_swapchain_pre_present\",\"attempt\":{},\"token\":{},\"nonce\":{},",
        "\"phase\":\"{}\",\"decoded_token\":{},\"decoded_nonce\":{},\"client_size\":[{},{}],",
        "\"marker_client\":{:?},\"control_client\":{:?},\"window_rect\":{:?},",
        "\"hwnd\":{},\"pid\":{},\"same_target\":{},\"same_geometry\":{},\"control_ok\":{},\"end_draw_ok\":true,",
        "\"present_hr\":{},\"end_draw_return_qpc\":{},\"read_end_qpc\":{},\"present_begin_qpc\":{},\"present_end_qpc\":{},",
        "\"prepare_ns\":{},\"marker_draw_cpu_ns\":{},\"readback_cpu_ns\":{},\"readback_bytes\":{}}}"),
        stamp.attempt,stamp.sequence,stamp.nonce,stamp.phase,ds,dn,v.w,v.h,
        stamp.boxes[0].0,stamp.boxes[1].0,stamp.geometry.window,stamp.hwnd,std::process::id(),
        stamp.same_target,stamp.same_geometry,stamp.static_ok,hr.map_or("null".into(),|h|h.to_string()),
        stamp.end_draw_return_qpc,stamp.read_end_qpc,
        stamp.present_begin_qpc.map_or("null".into(),|n|n.to_string()),stamp.present_end_qpc.map_or("null".into(),|n|n.to_string()),
        stamp.prepare_ns,stamp.draw_ns,stamp.read_ns,marker::PIXELS*4))?;
    STATE.with(|s| {let mut b=s.borrow_mut();let st=b.as_mut().unwrap();st.count+=1;st.bytes+=marker::PIXELS*4;});
    Ok(())
}
pub fn phase(name: &'static str, reuse: Option<u32>) {
    STATE.with(|s| {let mut b=s.borrow_mut();let st=b.as_mut().unwrap();st.phase=name;st.reuse=reuse;});
}
#[link(name="kernel32")]
extern "system" { fn QueryPerformanceCounter(value: *mut i64) -> i32; fn QueryPerformanceFrequency(value: *mut i64) -> i32; }
pub fn qpc() -> i64 {unsafe {let mut n=0;QueryPerformanceCounter(&mut n);n}}
pub fn boundary(name: &str,passed: bool) -> Result<(),String> {
    // Names are compile-time fixture labels, never error strings from user data.
    row(&format!("{{\"kind\":\"boundary\",\"case\":\"{name}\",\"passed\":{passed}}}"))?;
    if !passed {return Err(format!("fixture_boundary_failed:{name}"));} Ok(())
}
unsafe fn desktop_name(h: isize) -> Result<Vec<u16>,String> {
    let mut name=[0u16;256];let mut n=0;
    if GetUserObjectInformationW(h,UOI_NAME,name.as_mut_ptr().cast(),size_of::<[u16;256]>() as u32,&mut n)==0 {return Err("desktop_name_unavailable".into());}
    Ok(name.into_iter().take_while(|v|*v!=0).collect())
}
// Shared mapping is inherited only by the newly-created suspended child in its own Job.
use std::sync::atomic::{AtomicI32, AtomicIsize, Ordering};
#[repr(C)]
pub struct Shared {
    magic:u64, nonce:u64, parent_pid:u32, go:AtomicI32, hwnd:AtomicIsize,
    done:AtomicI32, error:AtomicI32, width:AtomicI32, height:AtomicI32, boxes:[i32;8],
}
#[link(name="kernel32")]
extern "system" {
    fn MapViewOfFile(mapping:isize,access:u32,high:u32,low:u32,bytes:usize)->*mut std::ffi::c_void;
    fn UnmapViewOfFile(base:*const std::ffi::c_void)->i32;
    fn SetEvent(event:isize)->i32;
    fn WaitForSingleObject(handle:isize,ms:u32)->u32;
    fn CloseHandle(handle:isize)->i32;
    fn IsProcessInJob(process:isize,job:isize,result:*mut i32)->i32;
}
#[link(name="user32")]
extern "system" {fn GetThreadDesktop(thread:u32)->isize;}
#[link(name="kernel32")]
extern "system" {fn GetCurrentThreadId()->u32;}
struct Channel {ptr:*mut Shared, mapping:isize,stop:isize,ready:isize}
thread_local! {static CHANNEL:RefCell<Option<Channel>>=const{RefCell::new(None)};}
impl Drop for Channel {fn drop(&mut self) {unsafe {UnmapViewOfFile(self.ptr.cast());CloseHandle(self.mapping);CloseHandle(self.stop);CloseHandle(self.ready);}}}
pub unsafe fn publish(h:isize,v:View)->Result<(),String> {
    CHANNEL.with(|ch| {let b=ch.borrow();let c=b.as_ref().ok_or("owned_channel_missing")?;
        let s=&mut *c.ptr;
        let name=crate::chrome::wide("HarborDock.Correlation.Nonce.v1");
        if SetPropW(h,name.as_ptr(),s.nonce as isize)==0 {return Err("nonce_property_failed".into());}
        let boxes=marker::layout(v.w,v.h,v.oy,v.dpi)?;
        s.boxes[..4].copy_from_slice(&boxes[0].0);s.boxes[4..].copy_from_slice(&boxes[1].0);
        s.width.store(v.w,Ordering::Release);s.height.store(v.h,Ordering::Release);s.hwnd.store(h,Ordering::Release);
        if SetEvent(c.ready)==0 {return Err("ready_signal_failed".into());} Ok(())
    })
}
pub fn wait_go()->Result<(),String> {
    let start=Instant::now();
    loop {
        let go=CHANNEL.with(|ch| {let b=ch.borrow();let c=b.as_ref().unwrap();unsafe {(*c.ptr).go.load(Ordering::Acquire)!=0}});
        let stopped=wait_stop(10);
        if stopped {return Err("stopped_before_capture".into());}
        if go {return Ok(());}
        if start.elapsed().as_secs()>=6 {return Err("capture_start_timeout".into());}
    }
}
pub fn wait_stop(ms:u32)->bool {
    let stopped=CHANNEL.with(|ch| {let b=ch.borrow();unsafe {WaitForSingleObject(b.as_ref().unwrap().stop,ms)==0}});
    unsafe {
        let mut m:MSG=zeroed();
        while PeekMessageW(&mut m,0,0,0,PM_REMOVE)!=0 {
            if m.message==WM_QUIT {return true;}
            if m.message==WM_PAINT {ValidateRect(m.hwnd,std::ptr::null());continue;}
            TranslateMessage(&m);DispatchMessageW(&m);
        }
    }
    stopped
}
pub fn completed() {CHANNEL.with(|ch| {let b=ch.borrow();unsafe {(*b.as_ref().unwrap().ptr).done.store(1,Ordering::Release)}});}
pub fn entry(args:&[std::ffi::OsString])->Result<(),String> {
    if args.len()==1 && args[0]=="--version" {println!("{IDENTITY}");return Ok(());}
    if args.len()!=6 || args[0]!="--correlation-child" {return Err("owned_correlation_parent_required".into());}
    let number=|i:usize| u64::from_str_radix(&args[i].to_string_lossy(),16).map_err(|_|"invalid_inherited_argument".to_string());
    let mapping=number(2)? as isize;let stop=number(3)? as isize;let ready=number(4)? as isize;let nonce=number(5)?;
    unsafe {
        assert_eq!(size_of::<Shared>(),80);
        let ptr=MapViewOfFile(mapping,0xf001f,0,0,size_of::<Shared>()).cast::<Shared>();
        if ptr.is_null() {return Err("owned_mapping_unavailable".into());}
        let channel=Channel{ptr,mapping,stop,ready};
        let s=&*ptr;let mut in_job=0;
        if s.magic!=0x444f434b57474331 || s.nonce!=nonce || s.parent_pid==0 || IsProcessInJob(-1,0,&mut in_job)==0 || in_job==0 {
            return Err("owned_mapping_or_job_mismatch".into());
        }
        let thread_desktop=GetThreadDesktop(GetCurrentThreadId());let input=OpenInputDesktop(0,0,1);
        if input==0 {return Err("input_desktop_unavailable".into());}
        let private=desktop_name(thread_desktop)?!=desktop_name(input)?;CloseDesktop(input);
        if private {return Err("current_input_desktop_required".into());}
        let file=OpenOptions::new().write(true).create_new(true).open(Path::new(&args[1])).map_err(|_|"new_trace_required")?;
        STATE.with(|s|*s.borrow_mut()=Some(State {file,nonce,next:0,phase:"setup",reuse:None,count:0,bytes:0,write_ns:0}));
        CHANNEL.with(|ch|*ch.borrow_mut()=Some(channel));
        let mut freq=0;QueryPerformanceFrequency(&mut freq);
        row(&format!("{{\"kind\":\"header\",\"schema\":1,\"source_commit\":\"876345d1ad51e91e0d53dcca6eb12c2ecc3acede\",\"nonce\":{nonce},\"pid\":{},\"qpc_frequency\":{freq},\"private_non_input_desktop\":false,\"on_input_desktop\":true,\"physical_scanout\":false}}",std::process::id()))?;
        let result=crate::window::run(crate::window::Run::CorrelationCheck);
        let counts=STATE.with(|s|{let b=s.borrow();let st=b.as_ref().unwrap();(st.count,st.bytes,st.write_ns)});
        row(&format!("{{\"kind\":\"footer\",\"completed\":{},\"submission_count\":{},\"readback_bytes\":{},\"trace_write_cpu_ns_before_footer\":{}}}",result.is_ok(),counts.0,counts.1,counts.2))?;
        STATE.with(|s|s.borrow_mut().take());CHANNEL.with(|ch|ch.borrow_mut().take()); result
    }
}
