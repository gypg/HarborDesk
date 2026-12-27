#pragma once
// Included after the Win32 helpers in capture.cpp.
struct Target {
    Handle job, mapping, stop, ready, process, thread;
    Shared* shared=nullptr;
    DWORD pid=0;
    HWND hwnd=nullptr;
    FILETIME created{};
    uint64_t nonce=0;
    std::wstring className, image, desktop;
    RECT expectedWindow{},expectedClient{};
    UINT expectedDpi=0;
    uint64_t expectedRegion=0;
    static uint64_t regionHash(HWND candidate) {
        HRGN region=CreateRectRgn(0,0,0,0);
        if(!region)return 0;
        uint64_t value=0;
        if(GetWindowRgn(candidate,region)>1) {
            const DWORD bytes=GetRegionData(region,0,nullptr);
            if(bytes&&bytes<=1024*1024) {
                std::vector<uint8_t> data(bytes,0);
                if(GetRegionData(region,bytes,reinterpret_cast<RGNDATA*>(data.data()))==bytes) {
                    value=1469598103934665603ull;
                    for(auto b:data)value=(value^b)*1099511628211ull;
                }
            }
        }
        DeleteObject(region);return value;
    }
    static bool markerRegion(HWND candidate) {
        HRGN region=CreateRectRgn(0,0,0,0);
        if(!region)return false;
        bool valid=GetWindowRgn(candidate,region)>1;
        RECT wr{};POINT origin{};
        valid=valid&&GetWindowRect(candidate,&wr)&&ClientToScreen(candidate,&origin);
        if(valid)for(const auto& box:{marker::Dynamic,marker::Static})
            for(int y=box[1];y<box[3];++y)for(int x=box[0];x<box[2];++x)
                if(!PtInRegion(region,x+origin.x-wr.left,y+origin.y-wr.top))valid=false;
        DeleteObject(region);return valid;
    }
    bool stopped=false;
    ~Target() { shutdown(); if(shared) UnmapViewOfFile(shared); }
    void releaseHandles() {
        if(shared) {UnmapViewOfFile(shared);shared=nullptr;}
        thread.reset();process.reset();ready.reset();stop.reset();mapping.reset();job.reset();
    }
    bool shutdown() {
        if(stopped) return true;
        stopped=true;
        if(stop.value) SetEvent(stop.value);
        bool graceful=true;
        if(process.value && WaitForSingleObject(process.value,4000)!=WAIT_OBJECT_0) {
            graceful=false;
            if(job.value) TerminateJobObject(job.value,22);
            WaitForSingleObject(process.value,2000);
        }
        return graceful;
    }
    void launch(const std::wstring& exe,const std::wstring& trace,bool control) {
        check_hresult(BCryptGenRandom(nullptr,reinterpret_cast<PUCHAR>(&nonce),sizeof(nonce),BCRYPT_USE_SYSTEM_PREFERRED_RNG));
        if(!nonce) nonce=1;
        className=control?L"HarborDock.Correlation.Control.v1":L"HarborDesk.IndependentDock.Interactive";image=exe;
        desktop=desktopName(GetThreadDesktop(GetCurrentThreadId()));
        job.reset(CreateJobObjectW(nullptr,nullptr));
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{}; limits.BasicLimitInformation.LimitFlags=JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if(!job.value || !SetInformationJobObject(job.value,JobObjectExtendedLimitInformation,&limits,sizeof(limits))) winrt::throw_hresult(lastError());
        SECURITY_ATTRIBUTES sa{sizeof(sa),nullptr,TRUE};
        mapping.reset(CreateFileMappingW(INVALID_HANDLE_VALUE,&sa,PAGE_READWRITE,0,sizeof(Shared),nullptr));
        stop.reset(CreateEventW(&sa,TRUE,FALSE,nullptr)); ready.reset(CreateEventW(&sa,TRUE,FALSE,nullptr));
        if(!mapping.value || !stop.value || !ready.value) winrt::throw_hresult(lastError());
        shared=static_cast<Shared*>(MapViewOfFile(mapping.value,FILE_MAP_ALL_ACCESS,0,0,sizeof(Shared)));
        if(!shared) winrt::throw_hresult(lastError());
        *shared={}; shared->magic=SharedMagic; shared->nonce=nonce; shared->parentPid=GetCurrentProcessId();
        
        std::wstring command=L"\""+image+L"\" --correlation-child \""+trace+L"\" ";
        for(auto value : {uint64_t(mapping.value),uint64_t(stop.value),uint64_t(ready.value),nonce}) {
            auto h=hex(value); command+=std::wstring(h.begin(),h.end())+L" ";
        }
        SIZE_T needed=0; InitializeProcThreadAttributeList(nullptr,1,0,&needed);
        std::vector<uint8_t> storage(needed);
        auto attributes=reinterpret_cast<LPPROC_THREAD_ATTRIBUTE_LIST>(storage.data());
        if(!InitializeProcThreadAttributeList(attributes,1,0,&needed)) winrt::throw_hresult(lastError());
        HANDLE inherited[]{mapping.value,stop.value,ready.value};
        if(!UpdateProcThreadAttribute(attributes,0,PROC_THREAD_ATTRIBUTE_HANDLE_LIST,inherited,sizeof(inherited),nullptr,nullptr)) {
            auto e=lastError(); DeleteProcThreadAttributeList(attributes); winrt::throw_hresult(e);
        }
        STARTUPINFOEXW si{}; si.StartupInfo.cb=sizeof(si); si.StartupInfo.dwFlags=STARTF_USESHOWWINDOW;
        si.StartupInfo.wShowWindow=SW_SHOWNOACTIVATE; si.lpAttributeList=attributes;si.StartupInfo.lpDesktop=desktop.data();
        PROCESS_INFORMATION pi{};
        const BOOL ok=CreateProcessW(image.c_str(),command.data(),nullptr,nullptr,TRUE,
            CREATE_SUSPENDED|CREATE_NO_WINDOW|EXTENDED_STARTUPINFO_PRESENT,nullptr,nullptr,&si.StartupInfo,&pi);
        const HRESULT error=ok?S_OK:lastError(); DeleteProcThreadAttributeList(attributes); check_hresult(error);
        process.reset(pi.hProcess); thread.reset(pi.hThread); pid=pi.dwProcessId;
        if(!AssignProcessToJobObject(job.value,process.value)) {
            auto e=lastError(); TerminateProcess(process.value,23); WaitForSingleObject(process.value,2000); winrt::throw_hresult(e);
        }
        FILETIME exit{},kernel{},user{};
        if(!GetProcessTimes(process.value,&created,&exit,&kernel,&user)) winrt::throw_hresult(lastError());
        if(ResumeThread(thread.value)==DWORD(-1)) winrt::throw_hresult(lastError());
        HANDLE waits[]{ready.value,process.value};
        const auto wait=WaitForMultipleObjects(2,waits,FALSE,10000);
        if(wait!=WAIT_OBJECT_0) {
            DWORD code=STILL_ACTIVE; GetExitCodeProcess(process.value,&code);
            emit("\"type\":\"fixture_start_failure\",\"wait_result\":"+std::to_string(wait)+",\"child_exit_code\":"+std::to_string(code));
            winrt::throw_hresult(HRESULT_FROM_WIN32(ERROR_TIMEOUT));
        }
        hwnd=reinterpret_cast<HWND>(read64(&shared->hwnd));
        if(!GetWindowRect(hwnd,&expectedWindow)||!GetClientRect(hwnd,&expectedClient))winrt::throw_hresult(lastError());
        expectedDpi=GetDpiForWindow(hwnd);expectedRegion=regionHash(hwnd);
        if(expectedClient.right!=marker::Width||expectedClient.bottom!=marker::Height||!expectedDpi||!expectedRegion)winrt::throw_hresult(E_UNEXPECTED);
    }
    std::string validate(HWND candidate) const {
        DWORD actual=0;
        if(!candidate || !IsWindow(candidate)) return "not_window";
        if(!GetWindowThreadProcessId(candidate,&actual) || actual!=pid) return "process_identity";
        if(GetProcessId(process.value)!=pid || WaitForSingleObject(process.value,0)!=WAIT_TIMEOUT) return "process_lifetime";
        BOOL own=FALSE;
        if(!IsProcessInJob(process.value,job.value,&own) || !own) return "job_identity";
        FILETIME creation{},exit{},kernel{},user{};
        if(!GetProcessTimes(process.value,&creation,&exit,&kernel,&user) || CompareFileTime(&creation,&created)!=0) return "process_creation_time";
        wchar_t path[32768]{}; DWORD length=32768;
        if(!QueryFullProcessImageNameW(process.value,0,path,&length) || _wcsicmp(path,image.c_str())) return "image_identity";
        wchar_t name[96]{};
        if(!GetClassNameW(candidate,name,96) || className!=name) return "class_identity";
        if(uint64_t(GetPropW(candidate,Property))!=nonce) return "window_nonce_property";
        if(candidate!=hwnd) return "window_identity";
        if(GetAncestor(candidate,GA_ROOT)!=candidate) return "not_top_level";
        if(desktopName(GetThreadDesktop(GetWindowThreadProcessId(candidate,nullptr)))!=desktop)return "desktop_identity";
        if(!onInputDesktop())return "input_desktop_changed";
        const auto style=GetWindowLongPtrW(candidate,GWL_EXSTYLE);
        if((style&(WS_EX_NOACTIVATE|WS_EX_APPWINDOW|WS_EX_TOOLWINDOW))!=(WS_EX_NOACTIVATE|WS_EX_APPWINDOW))return "noactivate_appwindow_style";
        RECT wr{},cr{};
        if(!GetWindowRect(candidate,&wr)||!GetClientRect(candidate,&cr)
            ||memcmp(&wr,&expectedWindow,sizeof(wr))||memcmp(&cr,&expectedClient,sizeof(cr))
            ||GetDpiForWindow(candidate)!=expectedDpi||!markerRegion(candidate))return "geometry_identity";
        return {};
    }
};
