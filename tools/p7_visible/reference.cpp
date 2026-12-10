// QA host for the original Lume 1.1.6 Dock. Links its real input, frame clock and layered renderer.
#include "platform/windows/dock/dock_window.h"
#include <commctrl.h>
#include <objbase.h>
#include <cmath>
#include <cstdio>
#include <map>
#include <fstream>
#include <filesystem>

namespace win = lume::platform::windows;
namespace dock = lume::dock;
constexpr UINT ReplayMove = WM_APP + 0x580, ReplayLeave = ReplayMove + 1;
static float peakScale = 1;
static unsigned delivered = 0, nativeLeaves = 0;

static LRESULT CALLBACK replay(HWND h, UINT m, WPARAM w, LPARAM l, UINT_PTR, DWORD_PTR data) {
    if (m == ReplayMove) {
        ++delivered;
        auto *dock = reinterpret_cast<win::DockWindow *>(data);
        if (delivered % 48 == 24)
            for (size_t i = 0; i < 7; ++i)
                peakScale = std::max(peakScale, dock->ScaleOf(i));
        DefSubclassProc(h, WM_MOUSEMOVE, 0, l);
        // The physical cursor is intentionally elsewhere. The driver supplies the leave event.
        TRACKMOUSEEVENT track{sizeof(track), TME_CANCEL | TME_LEAVE, h, 0};
        TrackMouseEvent(&track);
        return 0;
    }
    if (m == ReplayLeave)
        return DefSubclassProc(h, WM_MOUSELEAVE, 0, 0);
    if (m == WM_MOUSELEAVE) {
        ++nativeLeaves;
        return 0;
    } // TrackMouseEvent can already have queued a leave before cancellation.
    if (m == WM_MOUSEMOVE)
        return 0;
    if (m == WM_APP + 0x582) {
        auto *dock = reinterpret_cast<win::DockWindow *>(data);
        auto r = dock->IconBounds(0);
        std::printf("CHECK moves=%u ignored_native_leaves=%u peak=%.4f visible=%d front_icon=%d\n", delivered,
                    nativeLeaves, peakScale, (int)dock->LayersVisible(),
                    WindowFromPoint({(r.left + r.right) / 2, (r.top + r.bottom) / 2}) == h);
        std::fflush(stdout);
        PostQuitMessage(0);
        return 0;
    }
    if (m == WM_APP + 0x583)
        return static_cast<LRESULT>(reinterpret_cast<win::DockWindow *>(data)->MaterialState());
    if (m == WM_APP + 0x584)
        return std::lround(peakScale * 1000);
    if (m == WM_APP + 0x585)
        return delivered;
    return DefSubclassProc(h, m, w, l);
}

static LRESULT CALLBACK panel(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_PAINT) {
        PAINTSTRUCT ps{};
        HDC dc = BeginPaint(h, &ps);
        SetDCBrushColor(dc, RGB(35, 51, 68));
        FillRect(dc, &ps.rcPaint, (HBRUSH)GetStockObject(DC_BRUSH));
        EndPaint(h, &ps);
        return 0;
    }
    if (m == WM_MOUSEACTIVATE)
        return MA_NOACTIVATE;
    return DefWindowProcW(h, m, w, l);
}

int wmain(int argc, wchar_t **argv) {
    if (argc != 5 || (wcscmp(argv[4], L"transparent") && wcscmp(argv[4], L"liquid")))
        return 2;
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    if (FAILED(OleInitialize(nullptr)))
        return 3;
    HINSTANCE inst = GetModuleHandleW(nullptr);
    WNDCLASSW wc{};
    wc.lpfnWndProc = panel;
    wc.hInstance = inst;
    wc.lpszClassName = L"HarborQA.ReferenceBackground";
    if (!RegisterClassW(&wc))
        return 4;
    const int left = _wtoi(argv[1]), top = _wtoi(argv[2]);
    HWND plate =
        CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, wc.lpszClassName, L"HarborDock · Lume 对照",
                        WS_POPUP, left, top, 1, 1, nullptr, nullptr, inst, nullptr);
    if (!plate)
        return 5;
    const auto scale = GetDpiForWindow(plate) / 96.;
    const auto px = [&](float v) { return static_cast<int>(std::lround(v * scale)); };
    SetWindowPos(plate, HWND_TOP, left, top, px(860), px(330), SWP_SHOWWINDOW | SWP_NOACTIVATE);
    UpdateWindow(plate);
    int exitcode = 0;
    {
        win::DockWindowPorts ports{};
        ports.publishSlots = false;
        std::map<std::string, std::shared_ptr<win::WidgetBitmap>> art;
        std::vector<dock::Item> items{
            {dock::Kind::StartMenu, "start", "Start"},    {dock::Kind::Lume, "appearance", "Appearance"},
            {dock::Kind::Running, "edge", "Edge"},        {dock::Kind::Pinned, "music", "Music"},
            {dock::Kind::Separator, "divider", ""},       {dock::Kind::Launchpad, "apps", "Apps"},
            {dock::Kind::SystemTray, "center", "Control"}};
        struct Asset {
            const char *key;
            const char *file;
            unsigned side;
        };
        for (auto a : {Asset{"appearance", "lume.bgra", 256}, Asset{"edge", "edge.bgra", 128},
                       Asset{"music", "music.bgra", 256}}) {
            auto bmp = std::make_shared<win::WidgetBitmap>();
            bmp->width = bmp->height = a.side;
            bmp->pixels.resize(a.side * a.side);
            std::ifstream in(std::filesystem::path(argv[3]) / a.file, std::ios::binary);
            if (!in.read((char *)bmp->pixels.data(), bmp->pixels.size() * 4) || in.peek() != EOF)
                return 11;
            art.emplace(a.key, std::move(bmp));
        }
        ports.icon = [&](const auto &item) -> std::shared_ptr<const win::WidgetBitmap> {
            const auto it = art.find(item.path);
            return it == art.end() ? nullptr : it->second;
        };
        win::DockWindow window(inst, std::move(ports));
        win::DockAppearance look;
        look.transparent = !wcscmp(argv[4], L"transparent");
        look.reflection = true;
        // Anchor the native overlay in this owned plate; keep Windows' real work area untouched.
        win::DisplayMonitor mon{};
        mon.work = {left, top, left + px(860), top + px(192)};
        // Neutralise Lume's separate small-monitor fitting, so both clients use identical icon DIPs.
        mon.bounds = {left, top, left + px(2048), top + px(1152)};
        look.monitor = mon;
        look.bottomOffset = 10;
        if (!window.Show(std::move(items), look) || !window.SummonTemporarily(false))
            return 6;
        HWND icons = window.Handle();
        if (!SetWindowSubclass(icons, replay, 1, reinterpret_cast<DWORD_PTR>(&window)))
            return 7;
        RECT r{};
        GetWindowRect(icons, &r);
        const RECT rest = window.IconBounds(0);
        if (std::abs((rest.right - rest.left) - px(58)) > 1)
            return 12;
        std::printf("READY %lld %lld %ld %ld %ld %ld %u\n", (long long)(INT_PTR)icons,
                    (long long)(INT_PTR)plate, r.left, r.top, r.right, r.bottom, GetDpiForWindow(icons));
        std::fflush(stdout);
        const auto stop = SetTimer(nullptr, 0, 24000, nullptr);
        if (!stop)
            return 8;
        MSG m{};
        BOOL next;
        while ((next = GetMessageW(&m, nullptr, 0, 0)) > 0) {
            if (!m.hwnd && m.message == WM_TIMER && m.wParam == stop) {
                exitcode = 9;
                break;
            }
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        if (next < 0)
            exitcode = 10;
        KillTimer(nullptr, stop);
        RemoveWindowSubclass(icons, replay, 1);
        window.Stop();
    }
    DestroyWindow(plate);
    OleUninitialize();
    return exitcode;
}
