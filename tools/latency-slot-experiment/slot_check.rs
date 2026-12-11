//! Hidden diagnostic only: drive the real window callback with an owned semaphore.
use super::*;
use crate::live::permit::{Permit, READY_MSG};
use std::os::windows::io::{FromRawHandle, IntoRawHandle, OwnedHandle};
use std::time::Duration;
use windows_sys::Win32::System::Threading::{CreateSemaphoreW, ReleaseSemaphore};

fn need(ok: bool, message: &str) -> Result<(), String> {
    ok.then_some(()).ok_or_else(|| message.to_string())
}

unsafe fn install(h: HWND) -> Result<OwnedHandle, String> {
    let raw = CreateSemaphoreW(null(), 0, 1, null());
    if raw == 0 { return Err(std::io::Error::last_os_error().to_string()); }
    let writer = OwnedHandle::from_raw_handle(raw as _);
    let reader = writer.try_clone().map_err(|e| e.to_string())?;
    let gate = Permit::from_owned(h, reader.into_raw_handle() as _)?;
    with(|u| u.live.as_mut().ok_or("no DXGI device")?.install_fixture(gate))
        .ok_or("no UI")??;
    Ok(writer)
}

unsafe fn next(h: HWND) -> Result<MSG, String> {
    let until = Instant::now() + Duration::from_secs(2);
    let mut msg: MSG = zeroed();
    while PeekMessageW(&mut msg, h, READY_MSG, READY_MSG, PM_REMOVE) == 0 {
        if Instant::now() >= until { return Err("missing slot-ready message".into()); }
        std::thread::sleep(Duration::from_millis(1));
    }
    Ok(msg)
}

fn last() -> Option<i64> {
    with(|u| u.live.as_ref().and_then(|l| l.last_submitted_revision)).flatten()
}

pub(super) unsafe fn run(h: HWND) -> Result<(), String> {
    use std::os::windows::io::AsRawHandle;
    need(IsWindowVisible(h) == 0, "check window became visible")?;
    let writer = install(h)?;
    let v = view(h);
    // No ongoing animation clock: the last pose must arrive solely via READY_MSG.
    for (revision, pose) in [(1, Pose::Hover), (2, Pose::Return)] {
        with(|u| { u.scene = recording(pose); u.slot_revision = revision; });
        need(live_paint(v, true).ok_or("missing renderer")?? == false, "drew before permission")?;
    }
    need(last().is_none() && with(|u| u.ticking) == Some(false), "false submission or ticking")?;
    need(ReleaseSemaphore(writer.as_raw_handle() as _, 1, std::ptr::null_mut()) != 0, "signal fixture")?;
    let msg = next(h)?;
    SendMessageW(h, READY_MSG, 0, 0);
    need(last().is_none(), "wrong token submitted")?;
    DispatchMessageW(&msg);
    need(last() == Some(2), "wake did not submit the current, final revision")?;
    // Replay the same token. No fresh permission and no in-flight request.
    with(|u| u.slot_revision = 3);
    SendMessageW(h, READY_MSG, msg.wParam, 0);
    need(last() == Some(2), "replayed wake submitted another revision")?;

    // Leave a real message queued across device recreation, then deliver it
    // while the *new* renderer has a pending request and a reserved permission.
    need(!live_paint(v, true).ok_or("no renderer before rebuild")??, "fixture unexpectedly ready")?;
    need(ReleaseSemaphore(writer.as_raw_handle() as _, 1, std::ptr::null_mut()) != 0, "signal old device")?;
    let stale = next(h)?;
    display::queue(h, false);
    let mut recover = zeroed();
    need(PeekMessageW(&mut recover, h, display::RECOVER, display::RECOVER, PM_REMOVE) != 0, "no display reset")?;
    DispatchMessageW(&recover);
    let writer2 = install(h)?;
    need(!live_paint(view(h), true).ok_or("no new renderer")??, "new fixture unexpectedly ready")?;
    need(ReleaseSemaphore(writer2.as_raw_handle() as _, 1, std::ptr::null_mut()) != 0, "signal new device")?;
    let fresh = next(h)?;
    need(stale.wParam != fresh.wParam, "device reused a token")?;
    DispatchMessageW(&stale);
    need(last().is_none(), "old device consumed new permission")?;
    DispatchMessageW(&fresh);
    need(last() == Some(3), "new device missed its reserved frame")?;
    with(|u| u.slot_revision = 4);
    need(!live_paint(view(h), true).ok_or("no renderer at close")??, "expected a pending request at close")?;
    need(DestroyWindow(h) != 0 && IsWindow(h) == 0, "close while waiting failed")?;
    println!("PASS slot window: merged requests, final pose after idle, stale wake, pending rebuild, close while waiting");
    Ok(())
}
