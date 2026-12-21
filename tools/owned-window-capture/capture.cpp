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
struct Shared {
    uint64_t magic, nonce;
    DWORD parentPid;
    volatile LONG generation, token, faults, width, toolWindow;
    volatile LONG64 hwnd, decoy, paintedToken, paintedQpc, paintCount;
    volatile LONG error;
};
constexpr uint64_t SharedMagic=0x4f574e4544434150ull;
constexpr wchar_t Property[] = L"HarborOwnedCapture.Nonce.v1";
struct Fixture {
    Shared* shared;
    uint64_t nonce;
    uint32_t token=0;
    unsigned fault=0, width=marker::Width;
};
static LRESULT CALLBACK fixtureProc(HWND window, UINT msg, WPARAM w, LPARAM l) {
    auto state = reinterpret_cast<Fixture*>(GetWindowLongPtrW(window,GWLP_USERDATA));
    if(msg==WM_NCCREATE) {
        state=static_cast<Fixture*>(reinterpret_cast<CREATESTRUCTW*>(l)->lpCreateParams);
        SetWindowLongPtrW(window,GWLP_USERDATA,reinterpret_cast<LONG_PTR>(state));
    }
    if(msg==WM_MOUSEACTIVATE) return MA_NOACTIVATE;
    if(msg==WM_ERASEBKGND) return 1;
    if(msg==WM_TIMER && state) {
        const LONG before=read(&state->shared->generation);
        if(!(before&1)) {
            auto token=uint32_t(read(&state->shared->token));
            auto fault=unsigned(read(&state->shared->faults));
            auto width=unsigned(read(&state->shared->width));
            if(before==read(&state->shared->generation)) {
                state->token=token; state->fault=fault;
                if(width!=state->width && (width==marker::Width || width==480)) {
                    state->width=width;
                    SetWindowPos(window,nullptr,0,0,int(width),marker::Height,SWP_NOACTIVATE|SWP_NOMOVE|SWP_NOZORDER);
                }
            }
        }
        InvalidateRect(window,nullptr,FALSE); UpdateWindow(window); return 0;
    }
    if(msg==WM_PAINT && state) {
        PAINTSTRUCT ps{}; HDC dc=BeginPaint(window,&ps);
        auto pixels=marker::render(state->nonce,state->token,state->fault);
        BITMAPINFO info{}; info.bmiHeader.biSize=sizeof(BITMAPINFOHEADER);
        info.bmiHeader.biWidth=marker::Width; info.bmiHeader.biHeight=-int(marker::Height);
        info.bmiHeader.biPlanes=1; info.bmiHeader.biBitCount=32; info.bmiHeader.biCompression=BI_RGB;
        const int lines=SetDIBitsToDevice(dc,0,0,marker::Width,marker::Height,0,0,0,marker::Height,pixels.data(),&info,DIB_RGB_COLORS);
        const BOOL flushed=GdiFlush(); EndPaint(window,&ps);
        if(!lines || !flushed) InterlockedExchange(&state->shared->error,LONG(E_FAIL));
        InterlockedExchange64(&state->shared->paintedToken,state->token);
        InterlockedExchange64(&state->shared->paintedQpc,qpc());
        InterlockedIncrement64(&state->shared->paintCount); return 0;
    }
    if(msg==WM_DESTROY && state) { KillTimer(window,1); PostQuitMessage(0); return 0; }
    return DefWindowProcW(window,msg,w,l);
}
static uint64_t number(const wchar_t* text) {
    if(!text || !*text || wcslen(text)>16) throw winrt::hresult_invalid_argument();
    wchar_t* end=nullptr; const auto n=_wcstoui64(text,&end,16);
    if(!end || *end) throw winrt::hresult_invalid_argument(); return n;
}
static int fixtureMain(int argc,wchar_t** argv) {
    if(argc!=6) return 11;
    const auto mapping=reinterpret_cast<HANDLE>(number(argv[2]));
    const auto stop=reinterpret_cast<HANDLE>(number(argv[3]));
    const auto ready=reinterpret_cast<HANDLE>(number(argv[4]));
    const uint64_t nonce=number(argv[5]);
    auto shared=static_cast<Shared*>(MapViewOfFile(mapping,FILE_MAP_ALL_ACCESS,0,0,sizeof(Shared)));
    if(!shared || shared->magic!=SharedMagic || shared->nonce!=nonce) return 12;
    BOOL inJob=FALSE;
    if(!IsProcessInJob(GetCurrentProcess(),nullptr,&inJob) || !inJob) return 13;
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    std::string suffix=hex(nonce); std::wstring name=L"HarborOwnedCapture."+std::wstring(suffix.begin(),suffix.end());
    WNDCLASSW wc{}; wc.lpfnWndProc=fixtureProc; wc.hInstance=GetModuleHandleW(nullptr); wc.lpszClassName=name.c_str();
    if(!RegisterClassW(&wc)) return 14;
    Fixture state{shared,nonce}; state.token=uint32_t(read(&shared->token));
    RECT work{}; SystemParametersInfoW(SPI_GETWORKAREA,0,&work,0);
    const DWORD exStyle=WS_EX_NOACTIVATE|(shared->toolWindow?WS_EX_TOOLWINDOW:WS_EX_APPWINDOW);
    HWND window=CreateWindowExW(exStyle,name.c_str(),L"Owned-window capture diagnostic",WS_POPUP,
        std::max(work.left,work.right-int(marker::Width)-24),std::max(work.top,work.bottom-int(marker::Height)-24),
        marker::Width,marker::Height,nullptr,nullptr,wc.hInstance,&state);
    if(!window || !SetPropW(window,Property,reinterpret_cast<HANDLE>(nonce))) return 15;
    HWND decoy=CreateWindowExW(WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW,name.c_str(),L"Owned hidden decoy",WS_POPUP,
        0,0,32,32,nullptr,nullptr,wc.hInstance,nullptr);
    if(!decoy) return 16;
    SetWindowPos(window,HWND_BOTTOM,0,0,0,0,SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE|SWP_SHOWWINDOW);
    SetTimer(window,1,40,nullptr); UpdateWindow(window);
    InterlockedExchange64(&shared->hwnd,reinterpret_cast<LONG64>(window));
    InterlockedExchange64(&shared->decoy,reinterpret_cast<LONG64>(decoy)); SetEvent(ready);
    bool quit=false;
    while(!quit) {
        const DWORD result=MsgWaitForMultipleObjects(1,&stop,FALSE,100,QS_ALLINPUT);
        if(result==WAIT_OBJECT_0) break;
        MSG msg{};
        while(PeekMessageW(&msg,nullptr,0,0,PM_REMOVE)) {
            if(msg.message==WM_QUIT) {quit=true;break;}
            TranslateMessage(&msg); DispatchMessageW(&msg);
        }
    }
    RemovePropW(window,Property); DestroyWindow(decoy); DestroyWindow(window);
    UnregisterClassW(name.c_str(),wc.hInstance); UnmapViewOfFile(shared);
    CloseHandle(mapping); CloseHandle(stop); CloseHandle(ready); return 0;
}
#include "target.hpp"
#include "wgc.hpp"
struct Issued { std::string phase; int64_t at; unsigned faults,width; };
static int run(bool toolWindow) {
    winrt::init_apartment(winrt::apartment_type::multi_threaded);
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    HWND initialForeground=GetForegroundWindow();
    DWORD handlesBefore=0;GetProcessHandleCount(GetCurrentProcess(),&handlesBefore);
    LARGE_INTEGER frequency{}; QueryPerformanceFrequency(&frequency);
    emit("\"type\":\"header\",\"schema\":1,\"channel\":\"WGC_owned_window\",\"physical_scanout\":false,\"images_written\":0,\"qpc_frequency\":"+std::to_string(frequency.QuadPart));
    Target target; Capture capture;
    std::string stage="spawn_owned_fixture";
    bool ownForeground=false;
    int result=1;
    unsigned accepted=0,rejected=0,total=0;
    std::map<std::string,unsigned> phaseAccepted, reasons;
    std::map<std::string,std::set<uint64_t>> phaseHashes;
    std::set<uint32_t> changing;
    std::set<uint64_t> staticHashes;
    bool resizeRecoveryPending=false,unexplainedRejection=false;
    try {
        target.launch(toolWindow);
        if(!target.validate(target.hwnd).empty()) winrt::throw_hresult(E_ACCESSDENIED);
        emit("\"type\":\"binding\",\"process_job_image_creation_class_nonce_verified\":true,\"run_nonce\":\""+hex(target.nonce)+"\",\"window_visible\":"+(IsWindowVisible(target.hwnd)?std::string("true"):"false"));
        DWORD cloaked=0; const HRESULT cloakHr=DwmGetWindowAttribute(target.hwnd,DWMWA_CLOAKED,&cloaked,sizeof(cloaked));
        wchar_t desktopName[256]{},inputName[256]{}; DWORD needed=0;
        const BOOL desktopRead=GetUserObjectInformationW(GetThreadDesktop(GetCurrentThreadId()),UOI_NAME,desktopName,sizeof(desktopName),&needed);
        Handle input(OpenInputDesktop(0,FALSE,DESKTOP_READOBJECTS));
        const BOOL inputRead=input.value && GetUserObjectInformationW(input.value,UOI_NAME,inputName,sizeof(inputName),&needed);
        // Desktop handles require CloseDesktop, not CloseHandle.
        if(input.value) {CloseDesktop(reinterpret_cast<HDESK>(input.value));input.value=nullptr;}
        emit("\"type\":\"scene\",\"fixture_style\":\""+std::string(toolWindow?"noactivate_toolwindow":"noactivate_appwindow")+
            "\",\"input_desktop_comparison_available\":"+(desktopRead&&inputRead?"true":"false")+
            ",\"on_input_desktop\":"+(desktopRead&&inputRead&&!wcscmp(desktopName,inputName)?"true":"false")+
            ",\"cloaked_query_hresult\":\"0x"+hex(uint32_t(cloakHr),8)+"\",\"cloaked\":"+std::to_string(cloaked));
        auto decoy=target.validate(reinterpret_cast<HWND>(read64(&target.shared->decoy)));
        HWND wrongProcess=CreateWindowExW(0,L"STATIC",L"Owned hidden parent gate",WS_POPUP,0,0,16,16,nullptr,nullptr,GetModuleHandleW(nullptr),nullptr);
        auto wrong=target.validate(wrongProcess); if(wrongProcess) DestroyWindow(wrongProcess);
        for(const auto& entry : {std::make_pair("owned_decoy_wrong_property",decoy),std::make_pair("owned_parent_wrong_process",wrong),std::make_pair("null_window",target.validate(nullptr))}) {
            emit("\"type\":\"pre_capture_negative\",\"case\":\""+std::string(entry.first)+"\",\"rejected\":"+std::string(entry.second.empty()?"false":"true")+",\"reason\":\""+entry.second+"\",\"capture_item_created\":false");
            if(entry.second.empty()) winrt::throw_hresult(E_FAIL);
        }
        emit("\"type\":\"request\",\"phase\":\"initial\",\"token\":1,\"fault\":0,\"width\":512,\"qpc\":"+std::to_string(qpc()));
        stage="start_WGC"; capture.nonce=target.nonce; capture.start(target);
        std::map<uint32_t,Issued> issued; issued[1]={"initial",qpc(),0,512};
        struct Step {const char* phase;unsigned duration,token,fault,width;};
        const Step steps[]{
            {"still_a",800,10,0,512}, {"changing",1600,100,0,512},
            {"still_b",640,200,0,512}, {"reject_nonce",240,300,1,512},
            {"reject_crc",240,301,2,512}, {"reject_static",240,302,4,512},
            {"reject_size",320,303,0,480}, {"recovered_still",640,400,0,512}
        };
        stage="collect_frames";
        int64_t previousTime=-1;
        for(const auto& step:steps) {
            if(std::string(step.phase)=="reject_size") resizeRecoveryPending=true;
            const ULONGLONG started=GetTickCount64();
            uint32_t requested=step.token;
            issued[requested]={step.phase,qpc(),step.fault,step.width}; target.command(requested,step.fault,step.width);
            emit("\"type\":\"request\",\"phase\":\""+std::string(step.phase)+"\",\"token\":"+std::to_string(requested)+",\"fault\":"+std::to_string(step.fault)+",\"width\":"+std::to_string(step.width)+",\"qpc\":"+std::to_string(qpc()));
            while(GetTickCount64()-started<step.duration) {
                const auto elapsed=GetTickCount64()-started;
                if(std::string(step.phase)=="changing") {
                    const auto next=step.token+uint32_t(elapsed/140);
                    if(next!=requested) {
                        requested=next; issued[requested]={step.phase,qpc(),0,512}; target.command(requested,0,512);
                        emit("\"type\":\"request\",\"phase\":\"changing\",\"token\":"+std::to_string(requested)+",\"fault\":0,\"width\":512,\"qpc\":"+std::to_string(qpc()));
                    }
                }
                DWORD foregroundPid=0; GetWindowThreadProcessId(GetForegroundWindow(),&foregroundPid);
                if(foregroundPid==target.pid) {ownForeground=true;winrt::throw_hresult(E_ACCESSDENIED);}
                auto identity=target.validate(target.hwnd);
                if(!identity.empty()) {stage="binding_lost_"+identity;winrt::throw_hresult(E_ACCESSDENIED);}
                WaitForSingleObject(capture.signal->event.value,20);
                auto frame=capture.pool.TryGetNextFrame(); if(!frame) continue;
                const int64_t stamp=frame.SystemRelativeTime().count();
                const auto size=frame.ContentSize(); RECT geometry{},afterGeometry{};
                const bool geometryBefore=GetClientRect(target.hwnd,&geometry)!=FALSE;
                marker::Result r;
                if(!geometryBefore) r.reason="geometry_unavailable";
                else if(size.Width==marker::Width && size.Height==marker::Height &&
                        (geometry.right!=marker::Width || geometry.bottom!=marker::Height)) r.reason="geometry_transition";
                else r=capture.read(frame);
                const bool geometryAfter=GetClientRect(target.hwnd,&afterGeometry)!=FALSE;
                if(!geometryAfter) {r.accepted=false;r.reason="geometry_unavailable";}
                else if(geometryBefore && (geometry.right!=afterGeometry.right || geometry.bottom!=afterGeometry.bottom)) {
                    r.accepted=false;r.reason="geometry_transition";
                }
                if(stamp<=previousTime) {r.accepted=false;r.reason="nonincreasing_frame_time";}
                previousTime=stamp;
                const bool bindingAfter=target.validate(target.hwnd).empty();
                if(!bindingAfter) {r.accepted=false;r.reason="binding_changed_during_frame";}
                auto found=issued.find(r.token);
                if(r.accepted && found==issued.end()) {r.accepted=false;r.reason="unissued_token";}
                std::string phase=found==issued.end()?"unknown":found->second.phase;
                if(r.accepted && found->second.faults) {r.accepted=false;r.reason="fault_frame_unexpectedly_valid";}
                const bool resizeContext=resizeRecoveryPending &&
                    (std::string(step.phase)=="reject_size" || std::string(step.phase)=="recovered_still");
                const bool expectedReject=r.reason=="dynamic_nonce" || r.reason=="dynamic_crc" ||
                    r.reason=="static_packet" || r.reason=="dimensions" || r.reason=="geometry_transition" ||
                    (r.reason=="dynamic_pixels" && resizeContext);
                if(!r.accepted && !expectedReject) unexplainedRejection=true;
                if(r.accepted) {
                    ++accepted;++phaseAccepted[phase];phaseHashes[phase].insert(r.frameHash);
                    staticHashes.insert(r.staticHash);if(phase=="changing") changing.insert(r.token);
                } else {++rejected;++reasons[r.reason];}
                ++total;
                std::ostringstream o;
                o << "\"type\":\"frame\",\"index\":" << total << ",\"wgc_time_100ns\":" << stamp
                  << ",\"receive_qpc\":" << qpc() << ",\"phase\":\"" << phase << "\",\"requested_phase\":\"" << step.phase
                  << "\",\"requested_token\":" << requested << ",\"decoded_token\":";
                if(r.tokenDecoded) o << r.token; else o << "null";
                o << ",\"last_painted_token_at_receive\":" << read64(&target.shared->paintedToken)
                  << ",\"last_painted_qpc_at_receive\":" << read64(&target.shared->paintedQpc)
                  << ",\"width\":" << size.Width << ",\"height\":" << size.Height
                  << ",\"client_width_at_receive\":" << geometry.right << ",\"client_height_at_receive\":" << geometry.bottom
                  << ",\"client_width_after_read\":" << afterGeometry.right << ",\"client_height_after_read\":" << afterGeometry.bottom
                  << ",\"resize_transition_context\":" << (resizeContext?"true":"false")
                  << ",\"binding_before_and_after\":" << (bindingAfter?"true":"false") << ",\"accepted\":" << (r.accepted?"true":"false")
                  << ",\"reason\":\"" << r.reason << "\",\"frame_fnv64\":";
                if(r.accepted) o << '"' << hex(r.frameHash) << '"'; else o << "null";
                o << ",\"static_fnv64\":";
                if(r.accepted) o << '"' << hex(r.staticHash) << '"'; else o << "null";
                emit(o.str()); frame.Close();
                if(r.accepted && phase=="recovered_still") resizeRecoveryPending=false;
                if(total>500) {stage="frame_bound";winrt::throw_hresult(E_ABORT);}
            }
        }
        const bool still=phaseAccepted["still_a"]>=2 && phaseAccepted["still_b"]>=2 && phaseAccepted["recovered_still"]>=2
            && phaseHashes["still_a"].size()==1 && phaseHashes["still_b"].size()==1 && phaseHashes["recovered_still"].size()==1;
        const bool negatives=reasons["dynamic_nonce"] && reasons["dynamic_crc"] && reasons["static_packet"] && reasons["dimensions"];
        const bool unexpected=unexplainedRejection;
        const bool passed=still && negatives && changing.size()>=6 && staticHashes.size()==1 && !unexpected && !read(&target.shared->error);
        emit("\"type\":\"measurement\",\"accepted_frames\":"+std::to_string(accepted)+",\"rejected_frames\":"+std::to_string(rejected)+
            ",\"distinct_changing_tokens\":"+std::to_string(changing.size())+",\"distinct_static_hashes\":"+std::to_string(staticHashes.size())+
            ",\"still_phases_stable\":"+std::string(still?"true":"false")+",\"all_four_live_rejections_observed\":"+(negatives?"true":"false")+
            ",\"unexpected_rejections\":"+(unexpected?"true":"false")+",\"passed\":"+(passed?"true":"false"));
        result=passed?0:2;
    } catch(const winrt::hresult_error& e) {
        emit("\"type\":\"failure\",\"stage\":\""+stage+"\",\"hresult\":\"0x"+hex(uint32_t(e.code().value),8)+"\",\"frames_received\":"+std::to_string(total)); result=2;
    } catch(...) {hr("unexpected_exception",E_FAIL); result=1;}
    const HRESULT closed=capture.close(); hr("capture_close",closed);
    const bool graceful=target.shutdown();
    DWORD childExit=STILL_ACTIVE; if(target.process.value) GetExitCodeProcess(target.process.value,&childExit);
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION accounting{};
    bool jobRead=false; const ULONGLONG jobDeadline=GetTickCount64()+500;
    do {
        jobRead=target.job.value && QueryInformationJobObject(target.job.value,JobObjectBasicAccountingInformation,&accounting,sizeof(accounting),nullptr);
        if(!jobRead || !accounting.ActiveProcesses) break;
        Sleep(5);
    } while(GetTickCount64()<jobDeadline);
    DWORD foregroundPid=0; GetWindowThreadProcessId(GetForegroundWindow(),&foregroundPid);
    ownForeground=ownForeground || (target.pid && foregroundPid==target.pid);
    const bool cleaned=graceful && childExit==0 && jobRead && accounting.ActiveProcesses==0 && !ownForeground && SUCCEEDED(closed);
    capture.releaseGraphics(); target.releaseHandles();
    DWORD handlesAfter=0;GetProcessHandleCount(GetCurrentProcess(),&handlesAfter);
    if(!cleaned && result==0) result=1;
    emit("\"type\":\"cleanup\",\"graceful_child_exit\":"+std::string(graceful?"true":"false")+",\"child_exit_code\":"+std::to_string(childExit)+
        ",\"job_active_processes\":"+std::to_string(accounting.ActiveProcesses)+",\"owned_window_ever_foreground\":"+(ownForeground?"true":"false")+
        ",\"foreground_same_as_start\":"+(GetForegroundWindow()==initialForeground?"true":"false")+
        ",\"owned_handle_wrappers_explicitly_reset\":true,\"process_handles_before\":"+std::to_string(handlesBefore)+
        ",\"process_handles_after\":"+std::to_string(handlesAfter)+",\"job_exit_accounting_read\":"+(jobRead?"true":"false"));
    emit("\"type\":\"result\",\"status\":\""+std::string(result==0?"PASS_WINDOW_COMPOSITOR_ONLY":result==2?"BLOCKED_OR_INCOMPLETE":"FAIL")+"\",\"exit_code\":"+std::to_string(result)+",\"frames_received\":"+std::to_string(total)+",\"physical_scanout\":false");
    return result;
}
int wmain(int argc,wchar_t** argv) {
    try {
        if(argc==6 && !wcscmp(argv[1],L"--fixture")) return fixtureMain(argc,argv);
        if(argc==2 && !wcscmp(argv[1],L"--run-owned-fixture")) return run(false);
        if(argc==2 && !wcscmp(argv[1],L"--run-owned-toolwindow-control")) return run(true);
        emit("\"type\":\"usage\",\"error\":\"only_run_owned_fixture_is_public_no_external_target_allowed\""); return 64;
    } catch(const winrt::hresult_error& e) {hr("entry",e.code());return 2;}
      catch(...) {hr("entry",E_FAIL);return 1;}
}
