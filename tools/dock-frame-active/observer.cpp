#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <bcrypt.h>
#include <d3d11.h>
#include <dxgi.h>
#include <dwmapi.h>
#include <windows.graphics.capture.interop.h>
#include <windows.graphics.directx.direct3d11.interop.h>
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Graphics.Capture.h>
#include <winrt/Windows.Graphics.DirectX.h>
#include <winrt/Windows.Graphics.DirectX.Direct3D11.h>
#include <algorithm>
#include <iomanip>
#include <iostream>
#include <map>
#include <memory>
#include <mutex>
#include <atomic>
#include <set>
#include <sstream>
#include "marker.hpp"

using namespace winrt::Windows::Graphics::Capture;
using winrt::Windows::Graphics::DirectX::DirectXPixelFormat;
using WinDevice = winrt::Windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
using winrt::check_hresult;
struct Handle {
    HANDLE value = nullptr;
    Handle() = default;
    explicit Handle(HANDLE h):value(h) {}
    ~Handle() { if(value && value!=INVALID_HANDLE_VALUE) CloseHandle(value); }
    Handle(const Handle&) = delete; Handle& operator=(const Handle&) = delete;
    void reset(HANDLE h=nullptr) { if(value && value!=INVALID_HANDLE_VALUE) CloseHandle(value); value=h; }
};
static int64_t qpc() { LARGE_INTEGER n{}; QueryPerformanceCounter(&n); return n.QuadPart; }
static std::string hex(uint64_t n, unsigned width=16) {
    std::ostringstream o; o << std::hex << std::setfill('0') << std::setw(width) << n; return o.str();
}
static void emit(const std::string& body) { std::cout << '{' << body << "}\n" << std::flush; }
static void hr(const char* stage, HRESULT code) {
    emit("\"type\":\"api\",\"stage\":\""+std::string(stage)+"\",\"hresult\":\"0x"+hex(uint32_t(code),8)+"\"");
}
static HRESULT lastError() { return HRESULT_FROM_WIN32(GetLastError()); }
static LONG read(volatile LONG* p) { return InterlockedCompareExchange(p,0,0); }
static LONG64 read64(volatile LONG64* p) { return InterlockedCompareExchange64(p,0,0); }
struct alignas(8) Shared {
    uint64_t magic,nonce;DWORD parentPid;volatile LONG go;volatile LONG64 hwnd;
    volatile LONG done,error,width,height;LONG boxes[8];
};
static_assert(sizeof(Shared)==80,"shared_Rust_ABI");
constexpr uint64_t SharedMagic=0x444f434b57474331ull;
constexpr wchar_t Property[]=L"HarborDock.Correlation.Nonce.v1";
static std::wstring desktopName(HDESK desk) {
    wchar_t name[256]{};DWORD needed=0;
    if(!GetUserObjectInformationW(desk,UOI_NAME,name,sizeof(name),&needed))winrt::throw_hresult(lastError());
    return name;
}
static bool onInputDesktop() {
    auto input=OpenInputDesktop(0,FALSE,DESKTOP_READOBJECTS);
    if(!input) return false;
    bool matches=false;
    try {matches=desktopName(input)==desktopName(GetThreadDesktop(GetCurrentThreadId()));}
    catch(...) {CloseDesktop(input);throw;}
    CloseDesktop(input);return matches;
}
#include "target.hpp"
#include "timing.hpp"
#include "wgc.hpp"

static void emitCallbacks(Capture& capture) {
    if(capture.signal)for(const auto& entry:capture.signal->drain())emit(entry.json());
}

static int run(const std::wstring& image,const std::wstring& trace,bool control) {
    auto input=OpenInputDesktop(0,FALSE,DESKTOP_READOBJECTS);
    if(!input)winrt::throw_hresult(lastError());
    bool privateDesk=desktopName(input)!=desktopName(GetThreadDesktop(GetCurrentThreadId()));CloseDesktop(input);
    if(privateDesk)winrt::throw_hresult(E_ACCESSDENIED);
    winrt::init_apartment(winrt::apartment_type::multi_threaded);
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    HWND initialForeground=GetForegroundWindow();LARGE_INTEGER frequency{};QueryPerformanceFrequency(&frequency);
    emit("\"kind\":\"header\",\"schema\":1,\"timing_schema\":1,\"callback_snapshot_is_frame_binding\":false,\"channel\":\"WGC_owned_window\",\"target\":\"dock26_diagnostic\",\"private_non_input_desktop\":false,\"on_input_desktop\":true,\"physical_scanout\":false,\"images_written\":0,\"qpc_frequency\":"+std::to_string(frequency.QuadPart));
    Target target;Capture capture;std::string stage="launch_owned_dock";unsigned total=0,valid=0;bool foreground=false,observedFailure=false;int result=2;
    try {
        target.launch(image,trace,control);
        const auto identity=target.validate(target.hwnd);
        if(!identity.empty()){stage="binding_"+identity;winrt::throw_hresult(E_ACCESSDENIED);}
        RECT cr{};GetClientRect(target.hwnd,&cr);DWORD cloak=0;
        const auto cloakHr=DwmGetWindowAttribute(target.hwnd,DWMWA_CLOAKED,&cloak,sizeof(cloak));
        if(FAILED(cloakHr)||cloak||!IsWindowVisible(target.hwnd)||!onInputDesktop()) {
            stage="visible_input_desktop_gate";winrt::throw_hresult(E_ACCESSDENIED);
        }
        emit("\"kind\":\"binding\",\"nonce\":"+std::to_string(target.nonce)+",\"pid\":"+std::to_string(target.pid)+",\"hwnd\":"+std::to_string(uint64_t(target.hwnd))+",\"verified\":true,\"width\":"+std::to_string(cr.right)+",\"height\":"+std::to_string(cr.bottom)+",\"window_visible\":"+(IsWindowVisible(target.hwnd)?"true":"false")+",\"cloaked\":"+std::to_string(cloak)+",\"cloaked_hresult\":\"0x"+hex(uint32_t(cloakHr),8)+"\"");
        ULARGE_INTEGER creation{};creation.LowPart=target.created.dwLowDateTime;creation.HighPart=target.created.dwHighDateTime;
        emit("\"kind\":\"identity_details\",\"process_creation_100ns\":"+std::to_string(creation.QuadPart)+",\"class\":\"HarborDesk.IndependentDock.Interactive\",\"noactivate_appwindow\":true,\"on_input_desktop\":true,\"dpi\":"+std::to_string(target.expectedDpi)+",\"region_fnv64\":\""+hex(target.expectedRegion)+"\",\"window_rect\":["+std::to_string(target.expectedWindow.left)+","+std::to_string(target.expectedWindow.top)+","+std::to_string(target.expectedWindow.right)+","+std::to_string(target.expectedWindow.bottom)+"]");
        const auto parent=CreateWindowExW(0,L"STATIC",L"own hidden binding negative",WS_POPUP,0,0,1,1,nullptr,nullptr,GetModuleHandleW(nullptr),nullptr);
        for(auto entry:{std::make_pair("null",target.validate(nullptr)),std::make_pair("own_parent_wrong_pid",target.validate(parent))}) {
            emit("\"kind\":\"binding_negative\",\"case\":\""+std::string(entry.first)+"\",\"rejected\":"+(entry.second.empty()?"false":"true")+",\"capture_item_created\":false,\"reason\":\""+entry.second+"\"");
            if(entry.second.empty())winrt::throw_hresult(E_FAIL);
        }
        if(parent)DestroyWindow(parent);
        stage="WGC_start";
        try {capture.nonce=target.nonce;capture.start(target);}catch(...) {InterlockedExchange(&target.shared->go,1);throw;}
        InterlockedExchange(&target.shared->go,1);stage="WGC_collect";
        const auto deadline=GetTickCount64()+12000;int64_t previous=-1;ULONGLONG doneAt=0;
        while(GetTickCount64()<deadline) {
            if(!onInputDesktop()||GetForegroundWindow()!=initialForeground) {
                stage="desktop_or_foreground_changed";winrt::throw_hresult(E_ACCESSDENIED);
            }
            DWORD fgPid=0;GetWindowThreadProcessId(GetForegroundWindow(),&fgPid);
            if(fgPid==target.pid){foreground=true;winrt::throw_hresult(E_ACCESSDENIED);}
            if(!target.validate(target.hwnd).empty())winrt::throw_hresult(E_ACCESSDENIED);
            frame_timing::Frame timing;
            timing.waitBegin=qpc();timing.waitResult=WaitForSingleObject(capture.signal->event.value,20);timing.waitEnd=qpc();
            if(timing.waitResult==WAIT_FAILED)winrt::throw_hresult(lastError());
            timing.before=capture.signal->snapshot();timing.retrieveBegin=qpc();
            auto frame=capture.pool.TryGetNextFrame();timing.retrieveEnd=qpc();
            timing.after=capture.signal->snapshot();
            if(frame) {
                struct FrameScope {Direct3D11CaptureFrame& frame;~FrameScope(){try{frame.Close();}catch(...){}}} lease{frame};
                RECT before{},after{},wa{},wb{};
                const auto regionBefore=Target::regionHash(target.hwnd);
                bool geometryBefore=GetClientRect(target.hwnd,&before)&&GetWindowRect(target.hwnd,&wa);
                timing.stampBegin=qpc();auto stamp=frame.SystemRelativeTime().count();timing.stampEnd=qpc();
                auto size=frame.ContentSize();timing.readBegin=qpc();auto r=capture.read(frame,timing);timing.readEnd=qpc();
                bool bindingAfter=target.validate(target.hwnd).empty();
                bool geometryAfter=GetClientRect(target.hwnd,&after)&&GetWindowRect(target.hwnd,&wb);
                const auto regionAfter=Target::regionHash(target.hwnd);
                const bool fixedGeometry=geometryBefore&&geometryAfter&&!memcmp(&before,&after,sizeof(RECT))&&!memcmp(&wa,&wb,sizeof(RECT))&&before.right==marker::Width&&before.bottom==marker::Height;
                const bool regionStable=regionBefore&&regionBefore==regionAfter;
                bool geometry=fixedGeometry&&regionStable;
                if(!bindingAfter||!fixedGeometry){r.valid=false;r.reason="binding_or_geometry_changed";}
                else if(!regionStable){r.valid=false;r.reason="region_changed_during_read";}
                if(stamp<=previous){r.valid=false;r.reason="nonincreasing_wgc_time";}previous=stamp;
                ++total;if(r.valid)++valid;else if(r.reason!="region_changed_during_read")observedFailure=true;
                const auto receive=qpc();timing.dwm.sample();
                emit("\"kind\":\"frame\",\"index\":"+std::to_string(total)+",\"wgc_time_100ns\":"+std::to_string(stamp)+",\"receive_qpc\":"+std::to_string(receive)+",\"width\":"+std::to_string(size.Width)+",\"height\":"+std::to_string(size.Height)+",\"pid\":"+std::to_string(target.pid)+",\"hwnd\":"+std::to_string(uint64_t(target.hwnd))+",\"binding_before_and_after\":"+(bindingAfter?"true":"false")+",\"geometry_unchanged\":"+(geometry?"true":"false")+",\"pixels_valid\":"+(r.valid?"true":"false")+",\"reason\":\""+r.reason+"\",\"nonce\":"+std::to_string(r.nonce)+",\"token\":"+std::to_string(r.token)+",\"dynamic_fnv64\":\""+hex(r.dynamicHash)+"\",\"static_fnv64\":\""+hex(r.staticHash)+"\",\"timing\":"+timing.json());
                if(total>500)winrt::throw_hresult(E_ABORT);
            }
            emitCallbacks(capture);
            if(read(&target.shared->done)){if(!doneAt)doneAt=GetTickCount64();if(GetTickCount64()-doneAt>=400)break;}
        }
        result=valid&&!observedFailure?0:2;
    }catch(const winrt::hresult_error& e) {
        emit("\"kind\":\"failure\",\"stage\":\""+stage+"\",\"hresult\":\"0x"+hex(uint32_t(e.code().value),8)+"\",\"frames_received\":"+std::to_string(total));result=2;
    }catch(...) {hr("unexpected_exception",E_FAIL);result=1;}
    const auto closed=capture.close();hr("capture_close",closed);
    emitCallbacks(capture);
    if(capture.signal) {
        const auto stats=capture.signal->statistics();LARGE_INTEGER finalFrequency{};QueryPerformanceFrequency(&finalFrequency);
        emit("\"kind\":\"timing_summary\",\"schema\":1,\"callbacks_completed\":"+std::to_string(stats[0])
            +",\"callback_records_dropped\":"+std::to_string(stats[1])+",\"callback_record_errors\":"+std::to_string(stats[2])
            +",\"qpc_frequency_at_close\":"+std::to_string(finalFrequency.QuadPart));
    }
    // Do not stop the scripted draw trace early when WGC fails: preserve the independent Present evidence.
    if(target.shared&&target.process.value) {
        const auto waitUntil=GetTickCount64()+12000;
        while(!read(&target.shared->done)&&WaitForSingleObject(target.process.value,0)==WAIT_TIMEOUT&&GetTickCount64()<waitUntil)Sleep(20);
    }
    const bool graceful=target.shutdown();DWORD childExit=STILL_ACTIVE;
    if(target.process.value)GetExitCodeProcess(target.process.value,&childExit);
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION accounting{};bool jobRead=false;const auto jobDeadline=GetTickCount64()+500;
    do {jobRead=target.job.value&&QueryInformationJobObject(target.job.value,JobObjectBasicAccountingInformation,&accounting,sizeof(accounting),nullptr);
        if(!jobRead||!accounting.ActiveProcesses)break;Sleep(5);
    }while(GetTickCount64()<jobDeadline);
    const bool windowGone=!target.hwnd||!IsWindow(target.hwnd);
    const bool inputSame=onInputDesktop();
    if(!graceful||childExit||!jobRead||accounting.ActiveProcesses||foreground||FAILED(closed)||!windowGone||!inputSame||GetForegroundWindow()!=initialForeground)result=1;
    capture.releaseGraphics();target.releaseHandles();
    emit("\"kind\":\"cleanup\",\"graceful_child_exit\":"+std::string(graceful?"true":"false")+",\"child_exit_code\":"+std::to_string(childExit)+",\"job_active_processes\":"+std::to_string(accounting.ActiveProcesses)+",\"job_exit_accounting_read\":"+(jobRead?"true":"false")+",\"owned_window_ever_foreground\":"+(foreground?"true":"false")+",\"foreground_same_as_start\":"+(GetForegroundWindow()==initialForeground?"true":"false")+",\"input_desktop_unchanged\":"+(inputSame?"true":"false")+",\"owned_window_destroyed\":"+(windowGone?"true":"false")+",\"owned_handles_reset\":true");
    emit("\"kind\":\"result\",\"status\":\""+std::string(result==0?"PIXELS_RECEIVED_REVIEW_REQUIRED":result==2?"BLOCKED_OR_INCOMPLETE":"FAIL_CLEANUP_OR_INTERNAL")+"\",\"exit_code\":"+std::to_string(result)+",\"frames_received\":"+std::to_string(total)+",\"valid_pixels_frames\":"+std::to_string(valid));
    return result;
}
int wmain(int argc,wchar_t** argv) {
    try {
        if(argc==4&&!wcscmp(argv[1],L"--owned-dock-child"))return run(argv[2],argv[3],false);
        emit("\"kind\":\"usage\",\"error\":\"active_parent_owned_child_only_no_external_window_target\"");return 64;
    }catch(const winrt::hresult_error& e){hr("entry",e.code());return 2;}catch(...){hr("entry",E_FAIL);return 1;}
}
