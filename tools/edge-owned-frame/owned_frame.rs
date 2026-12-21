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
    fn OpenDesktopW(name: *const u16,flags: u32,inherit: i32,access: u32) -> isize;
    fn OpenInputDesktop(flags: u32,inherit: i32,access: u32) -> isize;
    fn SetThreadDesktop(desktop: isize) -> i32;
    fn CloseDesktop(desktop: isize) -> i32;
}
const UOI_NAME: i32=2;

pub const IDENTITY: &str = "HarborDesk Dock 0.6.0-preview.26 OWNED-FRAME diagnostic source=876345d1";
struct State { file: File, nonce: u32, next: u32, count: u32, bytes: usize, write_ns: u128 }
thread_local! { static STATE: RefCell<Option<State>> = const { RefCell::new(None) }; }
#[derive(PartialEq, Eq)]
struct Geometry { window: [i32;4], client: [i32;4], dpi: u32, region: Vec<u8> }
pub struct Stamp {
    hwnd: isize, pub nonce: u32, pub sequence: u32, pub boxes: [Rect;2], geometry: Geometry,
    pub prepare_ns: u128, pub draw_ns: u128, pub read_ns: u128, pub decoded: Option<(u32,u32)>,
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
    let (nonce,sequence)=STATE.with(|s| {
        let mut b=s.borrow_mut();let st=b.as_mut().ok_or("trace_not_initialized")?;
        st.next=st.next.checked_add(1).ok_or("sequence_exhausted")?;
        Ok::<_,String>((st.nonce,st.next))
    })?;
    Ok(Stamp {hwnd,nonce,sequence,boxes,geometry,prepare_ns:started.elapsed().as_nanos(),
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
    if stamp.decoded!=Some((stamp.nonce,stamp.sequence)) {return Err("stale_or_wrong_session_marker".into());}
    if !stamp.static_ok {return Err("static_control_changed".into());}
    if !stamp.same_geometry {return Err("geometry_changed_during_copy".into());}
    Ok(())
}
pub fn finish(stamp: Stamp,v: View,hr: Option<i32>) -> Result<(),String> {
    let (dn,ds)=stamp.decoded.ok_or("readback_not_decoded")?;
    row(&format!(concat!("{{\"kind\":\"frame\",\"source\":\"own_swapchain_pre_present\",\"sequence\":{},\"nonce\":{},",
        "\"decoded_sequence\":{},\"decoded_nonce\":{},\"view_dpi\":{},\"client_size\":[{},{}],\"view_origin\":[{},{}],",
        "\"marker_client\":{:?},\"control_client\":{:?},\"client_screen\":{:?},\"window_rect\":{:?},",
        "\"own_pid\":true,\"opaque\":true,\"same_target\":{},\"full_region_covered\":true,\"same_geometry\":{},",
        "\"control_ok\":{},\"end_draw_ok\":true,\"present_hr\":{},\"fill_rectangles\":{},\"copied_pixels\":{},",
        "\"readback_bytes\":{},\"prepare_ns\":{},\"marker_draw_cpu_ns\":{},\"readback_cpu_ns\":{}}}"),
        stamp.sequence,stamp.nonce,ds,dn,v.dpi,v.w,v.h,v.ox,v.oy,stamp.boxes[0].0,stamp.boxes[1].0,
        stamp.geometry.client,stamp.geometry.window,stamp.same_target,stamp.same_geometry,stamp.static_ok,
        hr.map_or("null".into(),|h|h.to_string()),marker::FILL_COUNT,marker::PIXELS,marker::PIXELS*4,
        stamp.prepare_ns,stamp.draw_ns,stamp.read_ns))?;
    STATE.with(|s| {let mut b=s.borrow_mut();let st=b.as_mut().unwrap();st.count+=1;st.bytes+=marker::PIXELS*4;});
    Ok(())
}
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
pub fn entry(args: &[std::ffi::OsString]) -> Result<(),String> {
    if args.len()==1 && args[0]=="--version" {println!("{IDENTITY}");return Ok(());}
    if args.len()!=2 || args[0]!="--owned-frame-check" {return Err("use --owned-frame-check NEW.jsonl on an owned private desktop".into());}
    let gate=std::env::var_os("HARBOR_OWNED_GATE").ok_or("parent_job_gate_required")?;
    let gate=Path::new(&gate);let waiting=Instant::now();
    while !gate.is_file() {
        if waiting.elapsed().as_secs()>=10 {return Err("parent_job_gate_timeout".into());}
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let desktop=std::env::var("HARBOR_OWNED_DESKTOP").map_err(|_|"private_desktop_required")?;
    if !desktop.starts_with("HarborOwnedFrame-") || desktop.len()>80 || !desktop.bytes().all(|b|b.is_ascii_alphanumeric() || b==b'-') {return Err("invalid_private_desktop_name".into());}
    let nonce=u32::from_str_radix(&std::env::var("HARBOR_OWNED_NONCE").map_err(|_|"nonce_required")?,16).map_err(|_|"invalid_nonce")?;
    unsafe {
        let d=OpenDesktopW(crate::chrome::wide(&desktop).as_ptr(),0,0,0x0083);
        if d==0 {return Err("private_desktop_open_failed".into());}
        let work=(|| {
            let input=OpenInputDesktop(0,0,1);
            if input==0 {return Err("input_desktop_query_failed".into());}
            let same=desktop_name(d)==desktop_name(input);CloseDesktop(input);
            if same {return Err("refusing_input_desktop".into());}
            if SetThreadDesktop(d)==0 {return Err("private_desktop_attach_failed".into());}
            let file=OpenOptions::new().write(true).create_new(true).open(Path::new(&args[1])).map_err(|_|"new_trace_required")?;
            STATE.with(|s|*s.borrow_mut()=Some(State {file,nonce,next:0,count:0,bytes:0,write_ns:0}));
            row(&format!("{{\"kind\":\"header\",\"schema\":1,\"source_commit\":\"876345d1ad51e91e0d53dcca6eb12c2ecc3acede\",\"nonce\":{nonce},\"private_non_input_desktop\":true,\"screen_capture\":false,\"dwm_observed\":false}}"))?;
            let result=crate::window::run(crate::window::Run::OwnedCheck);
            let counts=STATE.with(|s|{let b=s.borrow();let st=b.as_ref().unwrap();(st.count,st.bytes,st.write_ns)});
            row(&format!("{{\"kind\":\"footer\",\"completed\":{},\"frame_count\":{},\"readback_bytes\":{},\"trace_write_cpu_ns_before_footer\":{}}}",result.is_ok(),counts.0,counts.1,counts.2))?;
            STATE.with(|s|s.borrow_mut().take());
            result
        })();
        CloseDesktop(d); work
    }
}
