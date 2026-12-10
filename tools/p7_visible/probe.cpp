// A common observer for a layered window and a flip-model window. Retains only change bits, not images.
#include <windows.h>
#include <dwmapi.h>
#include <d3d11.h>
#include <dxgi1_2.h>
#include <wrl/client.h>
#include <cstdio>
#include <cstring>
#include <cstdint>
#include <vector>
using Microsoft::WRL::ComPtr;

struct Region {
    HWND backing{};
    RECT box{};
    DWORD pid{};
    bool found = false, blocked = false;
};
static bool contains(const RECT &a, const RECT &b) {
    return a.left <= b.left && a.top <= b.top && a.right >= b.right && a.bottom >= b.bottom;
}
static BOOL CALLBACK visit(HWND h, LPARAM l) {
    auto &r = *reinterpret_cast<Region *>(l);
    if (h == r.backing) {
        r.found = true;
        return FALSE;
    }
    if (!IsWindowVisible(h) || IsIconic(h))
        return TRUE;
    DWORD pid = 0, cloaked = 0;
    GetWindowThreadProcessId(h, &pid);
    if (pid == r.pid ||
        (SUCCEEDED(DwmGetWindowAttribute(h, DWMWA_CLOAKED, &cloaked, sizeof(cloaked))) && cloaked))
        return TRUE;
    RECT outer{}, intersect{};
    if (GetWindowRect(h, &outer) && IntersectRect(&intersect, &outer, &r.box)) {
        r.blocked = true;
        return FALSE;
    }
    return TRUE;
}
static bool owned(Region &r) {
    RECT client{};
    POINT p{};
    GetCursorPos(&p);
    if (!IsWindowVisible(r.backing) || IsIconic(r.backing) || PtInRect(&r.box, p) ||
        !GetClientRect(r.backing, &client))
        return false;
    MapWindowPoints(r.backing, nullptr, reinterpret_cast<POINT *>(&client), 2);
    if (!contains(client, r.box))
        return false;
    r.found = r.blocked = false;
    EnumWindows(visit, reinterpret_cast<LPARAM>(&r));
    return r.found && !r.blocked;
}
static void ok(HRESULT h) {
    if (FAILED(h))
        throw h;
}
static LONGLONG now() {
    LARGE_INTEGER v{};
    QueryPerformanceCounter(&v);
    return v.QuadPart;
}
struct Sample {
    LONGLONG stamp;
    UINT accumulated;
    int changed;
};

int wmain(int argc, wchar_t **argv) {
    try {
        if (argc != 8)
            return 2;
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        Region r{};
        r.backing = (HWND)(UINT_PTR)_wcstoui64(argv[1], nullptr, 10);
        r.pid = wcstoul(argv[2], nullptr, 10);
        DWORD owner = 0;
        GetWindowThreadProcessId(r.backing, &owner);
        wchar_t cls[96]{};
        GetClassNameW(r.backing, cls, 96);
        if (!owner || owner != r.pid ||
            (wcscmp(cls, L"HarborQA.ReferenceBackground") &&
             wcscmp(cls, L"HarborDesk.IndependentDock.Interactive")))
            return 3;
        const int w = _wtoi(argv[5]), h = _wtoi(argv[6]), ms = _wtoi(argv[7]);
        if (w < 8 || h < 8 || w > 1500 || h > 180 || ms < 1000 || ms > 20000)
            return 4;
        r.box.left = _wtoi(argv[3]);
        r.box.top = _wtoi(argv[4]);
        r.box.right = r.box.left + w;
        r.box.bottom = r.box.top + h;
        if (!owned(r)) {
            std::fprintf(stderr, "test surface obscured or cursor inside at start\n");
            return 5;
        }
        ComPtr<IDXGIFactory1> factory;
        ok(CreateDXGIFactory1(IID_PPV_ARGS(&factory)));
        ComPtr<IDXGIAdapter1> adapter;
        ComPtr<IDXGIOutput1> output;
        DXGI_OUTPUT_DESC out{};
        for (UINT a = 0; !output; ++a) {
            ComPtr<IDXGIAdapter1> candidate;
            auto ah = factory->EnumAdapters1(a, &candidate);
            if (ah == DXGI_ERROR_NOT_FOUND)
                break;
            ok(ah);
            for (UINT o = 0;; ++o) {
                ComPtr<IDXGIOutput> screen;
                auto oh = candidate->EnumOutputs(o, &screen);
                if (oh == DXGI_ERROR_NOT_FOUND)
                    break;
                ok(oh);
                ok(screen->GetDesc(&out));
                if (out.AttachedToDesktop && contains(out.DesktopCoordinates, r.box)) {
                    ok(screen.As(&output));
                    adapter = candidate;
                    break;
                }
            }
        }
        if (!output ||
            (out.Rotation != DXGI_MODE_ROTATION_IDENTITY && out.Rotation != DXGI_MODE_ROTATION_UNSPECIFIED))
            return 6;
        ComPtr<ID3D11Device> dev;
        ComPtr<ID3D11DeviceContext> ctx;
        ok(D3D11CreateDevice(adapter.Get(), D3D_DRIVER_TYPE_UNKNOWN, nullptr, 0, nullptr, 0,
                             D3D11_SDK_VERSION, &dev, nullptr, &ctx));
        ComPtr<IDXGIOutputDuplication> dup;
        ok(output->DuplicateOutput(dev.Get(), &dup));
        D3D11_TEXTURE2D_DESC d{};
        d.Width = w;
        d.Height = h;
        d.MipLevels = d.ArraySize = 1;
        d.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
        d.SampleDesc.Count = 1;
        d.Usage = D3D11_USAGE_STAGING;
        d.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
        ComPtr<ID3D11Texture2D> crop;
        ok(dev->CreateTexture2D(&d, nullptr, &crop));
        const UINT x = r.box.left - out.DesktopCoordinates.left, y = r.box.top - out.DesktopCoordinates.top;
        const D3D11_BOX box{x, y, 0, x + (UINT)w, y + (UINT)h, 1};
        std::vector<unsigned char> last(w * h * 4);
        bool seen = false;
        LARGE_INTEGER freq{};
        QueryPerformanceFrequency(&freq);
        const auto stop = now() + freq.QuadPart * ms / 1000;
        std::vector<Sample> samples;
        samples.reserve(2048);
        std::printf("READY %lld\n", freq.QuadPart);
        std::fflush(stdout);
        while (now() < stop) {
            DXGI_OUTDUPL_FRAME_INFO frame{};
            ComPtr<IDXGIResource> res;
            const auto result = dup->AcquireNextFrame(45, &frame, &res);
            if (result == DXGI_ERROR_WAIT_TIMEOUT)
                continue;
            ok(result);
            if (!owned(r)) {
                dup->ReleaseFrame();
                std::fprintf(stderr, "test surface obscured during acquisition\n");
                return 7;
            }
            if (!frame.LastPresentTime.QuadPart) {
                ok(dup->ReleaseFrame());
                continue;
            } // pointer-only update
            ComPtr<ID3D11Texture2D> tex;
            ok(res.As(&tex));
            ctx->CopySubresourceRegion(crop.Get(), 0, 0, 0, 0, tex.Get(), 0, &box);
            D3D11_MAPPED_SUBRESOURCE mapped{};
            ok(ctx->Map(crop.Get(), 0, D3D11_MAP_READ, 0, &mapped));
            bool changed = false;
            for (int j = 0; j < h; ++j) {
                const auto src = static_cast<const unsigned char *>(mapped.pData) + mapped.RowPitch * j;
                auto dest = last.data() + w * 4 * j;
                if (std::memcmp(dest, src, w * 4))
                    changed = true;
                std::memcpy(dest, src, w * 4);
            }
            ctx->Unmap(crop.Get(), 0);
            ok(dup->ReleaseFrame());
            samples.push_back(
                {frame.LastPresentTime.QuadPart, frame.AccumulatedFrames, seen ? int(changed) : -1});
            seen = true;
        }
        for (auto s : samples)
            std::printf("%lld,%u,%d\n", s.stamp, s.accumulated, s.changed);
        return seen ? 0 : 8;
    } catch (HRESULT h) {
        std::fprintf(stderr, "DXGI/D3D HRESULT 0x%08lx\n", (unsigned long)h);
        return 20;
    }
}
