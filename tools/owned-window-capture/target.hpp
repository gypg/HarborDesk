#pragma once
// Included after the Win32 helpers in capture.cpp.
struct Target {
    Handle job, mapping, stop, ready, process, thread;
    Shared* shared=nullptr;
    DWORD pid=0;
    HWND hwnd=nullptr;
    FILETIME created{};
    uint64_t nonce=0;
    std::wstring className, image;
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
    void launch(bool toolWindow) {
        check_hresult(BCryptGenRandom(nullptr,reinterpret_cast<PUCHAR>(&nonce),sizeof(nonce),BCRYPT_USE_SYSTEM_PREFERRED_RNG));
        if(!nonce) nonce=1;
        const auto s=hex(nonce); className=L"HarborOwnedCapture."+std::wstring(s.begin(),s.end());
        wchar_t executable[32768]{}; auto count=GetModuleFileNameW(nullptr,executable,32768);
        if(!count || count>=32768) winrt::throw_hresult(lastError()); image=executable;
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
        shared->width=marker::Width; shared->token=1;
        shared->toolWindow=toolWindow?1:0;
        std::wstring command=L"\""+image+L"\" --fixture ";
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
        si.StartupInfo.wShowWindow=SW_SHOWNOACTIVATE; si.lpAttributeList=attributes;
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
        const auto wait=WaitForMultipleObjects(2,waits,FALSE,5000);
        if(wait!=WAIT_OBJECT_0) {
            DWORD code=STILL_ACTIVE; GetExitCodeProcess(process.value,&code);
            emit("\"type\":\"fixture_start_failure\",\"wait_result\":"+std::to_string(wait)+",\"child_exit_code\":"+std::to_string(code));
            winrt::throw_hresult(HRESULT_FROM_WIN32(ERROR_TIMEOUT));
        }
        hwnd=reinterpret_cast<HWND>(read64(&shared->hwnd));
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
        return {};
    }
    void command(uint32_t token,unsigned faults,unsigned width) {
        InterlockedIncrement(&shared->generation);
        InterlockedExchange(&shared->token,LONG(token)); InterlockedExchange(&shared->faults,LONG(faults));
        InterlockedExchange(&shared->width,LONG(width)); InterlockedIncrement(&shared->generation);
    }
};
