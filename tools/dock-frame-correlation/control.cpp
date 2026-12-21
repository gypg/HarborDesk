// Minimal private-desktop control; its frames can never be counted as Dock evidence.
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <algorithm>
#include <iostream>
#include "marker.hpp"
struct alignas(8) Shared {
    uint64_t magic,nonce;DWORD parentPid;volatile LONG go;volatile LONG64 hwnd;
    volatile LONG done,error,width,height;LONG boxes[8];
};
static_assert(sizeof(Shared)==80,"shared_ABI");
struct State {Shared* s;uint32_t token=0;};
static LRESULT CALLBACK proc(HWND h,UINT m,WPARAM w,LPARAM l) {
    auto st=reinterpret_cast<State*>(GetWindowLongPtrW(h,GWLP_USERDATA));
    if(m==WM_NCCREATE) {st=static_cast<State*>(reinterpret_cast<CREATESTRUCTW*>(l)->lpCreateParams);SetWindowLongPtrW(h,GWLP_USERDATA,reinterpret_cast<LONG_PTR>(st));}
    if(m==WM_MOUSEACTIVATE)return MA_NOACTIVATE;
    if(m==WM_PAINT&&st) {
        PAINTSTRUCT ps{};auto dc=BeginPaint(h,&ps);std::vector<uint32_t> pixels(marker::Width*marker::Height,0xff303030);
        auto p=marker::packet(st->s->nonce,st->token);const uint8_t fixed[]{0xa6,0x5c,0x39,0xd2};
        auto paste=[&](const std::vector<uint32_t>& src,const std::array<int,4>& r){
            for(int y=r[1];y<r[3];++y)for(int x=r[0];x<r[2];++x)pixels[y*marker::Width+x]=src[(y-r[1])*(r[2]-r[0])+x-r[0]];
        };
        paste(marker::reference(p.data(),p.size()),marker::Dynamic);paste(marker::reference(fixed,4),marker::Static);
        BITMAPINFO info{};info.bmiHeader.biSize=sizeof(BITMAPINFOHEADER);info.bmiHeader.biWidth=marker::Width;info.bmiHeader.biHeight=-marker::Height;info.bmiHeader.biPlanes=1;info.bmiHeader.biBitCount=32;
        auto n=SetDIBitsToDevice(dc,0,0,marker::Width,marker::Height,0,0,0,marker::Height,pixels.data(),&info,DIB_RGB_COLORS);
        if(!n||!GdiFlush())InterlockedExchange(&st->s->error,1);EndPaint(h,&ps);return 0;
    }
    return DefWindowProcW(h,m,w,l);
}
static uint64_t number(const wchar_t* text){wchar_t* end=nullptr;auto n=_wcstoui64(text,&end,16);if(!end||*end)throw 1;return n;}
static std::wstring desktop(HDESK h){wchar_t b[256]{};DWORD size=0;if(!GetUserObjectInformationW(h,UOI_NAME,b,sizeof(b),&size))throw 2;return b;}
int wmain(int argc,wchar_t** argv) {
    try {
        if(argc!=7||wcscmp(argv[1],L"--correlation-child"))return 64;
        auto mapping=reinterpret_cast<HANDLE>(number(argv[3]));auto stop=reinterpret_cast<HANDLE>(number(argv[4]));auto ready=reinterpret_cast<HANDLE>(number(argv[5]));auto nonce=number(argv[6]);
        auto s=static_cast<Shared*>(MapViewOfFile(mapping,FILE_MAP_ALL_ACCESS,0,0,sizeof(Shared)));
        if(!s||s->magic!=0x444f434b57474331ull||s->nonce!=nonce)return 11;
        BOOL job=FALSE;if(!IsProcessInJob(GetCurrentProcess(),nullptr,&job)||!job)return 12;
        auto input=OpenInputDesktop(0,FALSE,DESKTOP_READOBJECTS);if(!input)return 13;
        bool own=desktop(input)!=desktop(GetThreadDesktop(GetCurrentThreadId()));CloseDesktop(input);if(!own)return 14;
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        WNDCLASSW wc{};wc.hInstance=GetModuleHandleW(nullptr);wc.lpfnWndProc=proc;wc.lpszClassName=L"HarborDock.Correlation.Control.v1";
        if(!RegisterClassW(&wc))return 15;State state{s};
        auto h=CreateWindowExW(WS_EX_NOACTIVATE|WS_EX_APPWINDOW,wc.lpszClassName,L"Private owned control",WS_POPUP,40,40,860,144,nullptr,nullptr,wc.hInstance,&state);
        if(!h||!SetPropW(h,L"HarborDock.Correlation.Nonce.v1",reinterpret_cast<HANDLE>(nonce)))return 16;
        s->width=860;s->height=144;std::copy(marker::Dynamic.begin(),marker::Dynamic.end(),s->boxes);std::copy(marker::Static.begin(),marker::Static.end(),s->boxes+4);
        ShowWindow(h,SW_SHOWNOACTIVATE);InterlockedExchange64(&s->hwnd,reinterpret_cast<LONG64>(h));SetEvent(ready);
        auto started=GetTickCount64();
        while(!InterlockedCompareExchange(&s->go,0,0)&&WaitForSingleObject(stop,10)==WAIT_TIMEOUT) {if(GetTickCount64()-started>6000)return 17;}
        for(uint32_t token=1;token<=12&&WaitForSingleObject(stop,0)==WAIT_TIMEOUT;++token) {
            state.token=token;InvalidateRect(h,nullptr,FALSE);UpdateWindow(h);auto until=GetTickCount64()+140;
            while(GetTickCount64()<until&&WaitForSingleObject(stop,10)==WAIT_TIMEOUT){MSG msg{};while(PeekMessageW(&msg,nullptr,0,0,PM_REMOVE)){TranslateMessage(&msg);DispatchMessageW(&msg);}}
        }
        InterlockedExchange(&s->done,1);WaitForSingleObject(stop,4000);
        RemovePropW(h,L"HarborDock.Correlation.Nonce.v1");DestroyWindow(h);UnregisterClassW(wc.lpszClassName,wc.hInstance);
        UnmapViewOfFile(s);CloseHandle(mapping);CloseHandle(stop);CloseHandle(ready);return 0;
    } catch(...) {return 1;}
}
