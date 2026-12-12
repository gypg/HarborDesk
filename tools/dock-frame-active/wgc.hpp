#pragma once
struct Capture {
    winrt::com_ptr<ID3D11Device> device;
    winrt::com_ptr<ID3D11DeviceContext> context;
    WinDevice winDevice{nullptr};
    GraphicsCaptureItem item{nullptr};
    Direct3D11CaptureFramePool pool{nullptr};
    GraphicsCaptureSession session{nullptr};
    winrt::event_token arrived{};
    struct Signal {
        Handle event{CreateEventW(nullptr,FALSE,FALSE,nullptr)};
        std::mutex mutex;
        std::vector<frame_timing::Callback> pending;
        frame_timing::Callback latest{};
        uint64_t completed=0,dropped=0;
        std::atomic<uint64_t> errors{0};
        void notify(int64_t entry) noexcept {
            try {
                std::lock_guard<std::mutex> lock(mutex);
                frame_timing::Callback record;record.entry=entry;record.sequence=++completed;
                record.threadId=GetCurrentThreadId();record.signalBegin=qpc();
                record.signalled=SetEvent(event.value)!=FALSE;record.exit=qpc();latest=record;
                if(!record.signalled)++errors;
                if(pending.size()<1024)pending.push_back(record);else ++dropped;
            }catch(...) {++errors;SetEvent(event.value);}
        }
        frame_timing::Snapshot snapshot() {
            std::lock_guard<std::mutex> lock(mutex);
            return {latest.sequence,latest.entry,latest.exit};
        }
        std::vector<frame_timing::Callback> drain() {
            std::lock_guard<std::mutex> lock(mutex);
            std::vector<frame_timing::Callback> records;records.swap(pending);return records;
        }
        std::array<uint64_t,3> statistics() {
            std::lock_guard<std::mutex> lock(mutex);return {completed,dropped,errors.load()};
        }
    };
    std::shared_ptr<Signal> signal=std::make_shared<Signal>();
    winrt::com_ptr<ID3D11Texture2D> staging;
    uint64_t nonce=0;
    HRESULT close() noexcept {
        HRESULT code=S_OK;
        try {if(pool && arrived.value) {pool.FrameArrived(arrived);arrived={};}} catch(...) {code=winrt::to_hresult();}
        staging=nullptr;
        try {if(session) session.Close();} catch(...) {code=winrt::to_hresult();}
        session=nullptr;
        try {if(pool) pool.Close();} catch(...) {code=winrt::to_hresult();}
        pool=nullptr; item=nullptr; return code;
    }
    void releaseGraphics() {staging=nullptr;winDevice=nullptr;context=nullptr;device=nullptr;signal.reset();}
    ~Capture() {close();}
    void start(const Target& target) {
        if(!signal->event.value)winrt::throw_hresult(lastError());
        if(!target.validate(target.hwnd).empty()) winrt::throw_hresult(E_ACCESSDENIED);
        if(!GraphicsCaptureSession::IsSupported()) winrt::throw_hresult(HRESULT_FROM_WIN32(ERROR_NOT_SUPPORTED));
        D3D_FEATURE_LEVEL level{};
        auto code=D3D11CreateDevice(nullptr,D3D_DRIVER_TYPE_HARDWARE,nullptr,D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            nullptr,0,D3D11_SDK_VERSION,device.put(),&level,context.put()); hr("D3D11CreateDevice.hardware",code);
        if(FAILED(code)) {
            code=D3D11CreateDevice(nullptr,D3D_DRIVER_TYPE_WARP,nullptr,D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                nullptr,0,D3D11_SDK_VERSION,device.put(),&level,context.put()); hr("D3D11CreateDevice.warp",code);
        }
        check_hresult(code);
        auto dxgi=device.as<IDXGIDevice>(); winrt::com_ptr<IInspectable> inspectable;
        check_hresult(CreateDirect3D11DeviceFromDXGIDevice(dxgi.get(),inspectable.put())); winDevice=inspectable.as<WinDevice>();
        auto factory=winrt::get_activation_factory<GraphicsCaptureItem,IGraphicsCaptureItemInterop>();
        // Only this target passed the owned process/job/window gate.
        code=factory->CreateForWindow(target.hwnd,winrt::guid_of<GraphicsCaptureItem>(),winrt::put_abi(item));
        hr("IGraphicsCaptureItemInterop.CreateForWindow",code); check_hresult(code);
        auto size=item.Size();
        emit("\"type\":\"item\",\"width\":"+std::to_string(size.Width)+",\"height\":"+std::to_string(size.Height));
        if(size.Width!=marker::Width || size.Height!=marker::Height) winrt::throw_hresult(E_UNEXPECTED);
        pool=Direct3D11CaptureFramePool::CreateFreeThreaded(winDevice,DirectXPixelFormat::B8G8R8A8UIntNormalized,2,size);
        arrived=pool.FrameArrived([lease=signal](auto const&,auto const&) {const auto entry=qpc();lease->notify(entry);});
        session=pool.CreateCaptureSession(item);
        session.IsCursorCaptureEnabled(false);
        session.StartCapture(); hr("GraphicsCaptureSession.StartCapture",S_OK);
    }

    std::vector<uint32_t> crop(ID3D11Texture2D* source,const std::array<int,4>& box,frame_timing::Crop& timing) {
        D3D11_TEXTURE2D_DESC d{};d.Width=box[2]-box[0];d.Height=box[3]-box[1];d.MipLevels=1;d.ArraySize=1;
        d.Format=DXGI_FORMAT_B8G8R8A8_UNORM;d.SampleDesc.Count=1;d.Usage=D3D11_USAGE_STAGING;d.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
        winrt::com_ptr<ID3D11Texture2D> dest;check_hresult(device->CreateTexture2D(&d,nullptr,dest.put()));
        D3D11_BOX region{UINT(box[0]),UINT(box[1]),0,UINT(box[2]),UINT(box[3]),1};
        timing.copyBegin=qpc();context->CopySubresourceRegion(dest.get(),0,0,0,0,source,0,&region);timing.copyEnd=qpc();
        D3D11_MAPPED_SUBRESOURCE mapped{};timing.mapBegin=qpc();
        const auto mappedResult=context->Map(dest.get(),0,D3D11_MAP_READ,0,&mapped);timing.mapEnd=qpc();check_hresult(mappedResult);
        std::vector<uint32_t> pixels;
        for(UINT y=0;y<d.Height;++y){auto p=reinterpret_cast<const uint32_t*>(static_cast<const uint8_t*>(mapped.pData)+y*mapped.RowPitch);pixels.insert(pixels.end(),p,p+d.Width);}
        timing.cpuCopyEnd=qpc();context->Unmap(dest.get(),0);timing.unmapEnd=qpc();return pixels;
    }
    marker::Result read(const Direct3D11CaptureFrame& frame,frame_timing::Frame& timing) {
        marker::Result r;auto size=frame.ContentSize();
        if(size.Width!=marker::Width||size.Height!=marker::Height){r.reason="dimensions";return r;}
        auto access=frame.Surface().as<::Windows::Graphics::DirectX::Direct3D11::IDirect3DDxgiInterfaceAccess>();
        winrt::com_ptr<ID3D11Texture2D> texture;
        check_hresult(access->GetInterface(__uuidof(ID3D11Texture2D),texture.put_void()));D3D11_TEXTURE2D_DESC d{};texture->GetDesc(&d);
        if(d.Width<marker::Width||d.Height<marker::Height||d.Format!=DXGI_FORMAT_B8G8R8A8_UNORM){r.reason="texture_bounds_or_format";return r;}
        frame_timing::Crop dynamicTiming;dynamicTiming.label="dynamic";
        auto dynamic=crop(texture.get(),marker::Dynamic,dynamicTiming);timing.crops.push_back(dynamicTiming);
        frame_timing::Crop staticTiming;staticTiming.label="static";
        auto fixed=crop(texture.get(),marker::Static,staticTiming);timing.crops.push_back(staticTiming);
        return marker::identify(dynamic,fixed,nonce);
    }
};
