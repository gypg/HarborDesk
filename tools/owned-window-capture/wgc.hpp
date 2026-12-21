#pragma once
struct Capture {
    winrt::com_ptr<ID3D11Device> device;
    winrt::com_ptr<ID3D11DeviceContext> context;
    WinDevice winDevice{nullptr};
    GraphicsCaptureItem item{nullptr};
    Direct3D11CaptureFramePool pool{nullptr};
    GraphicsCaptureSession session{nullptr};
    winrt::event_token arrived{};
    struct Signal { Handle event{CreateEventW(nullptr,FALSE,FALSE,nullptr)}; };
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
        arrived=pool.FrameArrived([lease=signal](auto const&,auto const&) {SetEvent(lease->event.value);});
        session=pool.CreateCaptureSession(item);
        session.IsCursorCaptureEnabled(false);
        session.StartCapture(); hr("GraphicsCaptureSession.StartCapture",S_OK);
    }
    marker::Result read(const Direct3D11CaptureFrame& frame) {
        auto size=frame.ContentSize();
        if(size.Width!=marker::Width || size.Height!=marker::Height) {
            marker::Result r; r.reason="dimensions"; return r;
        }
        auto access=frame.Surface().as<::Windows::Graphics::DirectX::Direct3D11::IDirect3DDxgiInterfaceAccess>();
        winrt::com_ptr<ID3D11Texture2D> texture;
        check_hresult(access->GetInterface(__uuidof(ID3D11Texture2D),texture.put_void()));
        D3D11_TEXTURE2D_DESC desc{}; texture->GetDesc(&desc);
        if(desc.Width!=marker::Width || desc.Height!=marker::Height || desc.Format!=DXGI_FORMAT_B8G8R8A8_UNORM) {
            marker::Result r; r.reason="texture_dimensions_or_format"; return r;
        }
        if(!staging) {
            desc.Usage=D3D11_USAGE_STAGING; desc.BindFlags=0; desc.CPUAccessFlags=D3D11_CPU_ACCESS_READ; desc.MiscFlags=0;
            check_hresult(device->CreateTexture2D(&desc,nullptr,staging.put()));
        }
        context->CopyResource(staging.get(),texture.get());
        D3D11_MAPPED_SUBRESOURCE mapped{}; check_hresult(context->Map(staging.get(),0,D3D11_MAP_READ,0,&mapped));
        auto r=marker::decode(static_cast<uint8_t*>(mapped.pData),size_t(mapped.RowPitch)*marker::Height,
                             mapped.RowPitch,marker::Width,marker::Height,nonce);
        context->Unmap(staging.get(),0); return r;
    }
};
