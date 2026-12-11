#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <wct.h>
#include <algorithm>
#include <array>
#include <atomic>
#include <cstdint>
#include <iomanip>
#include <iostream>
#include <stdexcept>
#include <vector>
#pragma comment(lib, "advapi32.lib")

// No ETW controller, process enumeration, symbolization, stack capture or object names.
static LONGLONG origin = 0, frequency = 0;
static DWORD own_pid = 0, controller_tid = 0;
static std::atomic<unsigned long long> sink{0};
static LONGLONG qpc() { LARGE_INTEGER v{}; if (!QueryPerformanceCounter(&v)) throw std::runtime_error("qpc"); return v.QuadPart; }
static unsigned long long ft(FILETIME v) { return (static_cast<unsigned long long>(v.dwHighDateTime) << 32) | v.dwLowDateTime; }
static void check(bool v, const char* name) { if (!v) throw std::runtime_error(name); }

struct Counter {
    LONGLONG before{}, after{};
    unsigned long long kernel{}, user{}, cycles{};
    DWORD times_error{}, cycles_error{};
};
static Counter counter(HANDLE thread) {
    check(GetProcessIdOfThread(thread) == own_pid, "foreign_thread_rejected");
    Counter r{};
    r.before = qpc() - origin;
    FILETIME a{}, b{}, k{}, u{};
    if (!GetThreadTimes(thread, &a, &b, &k, &u)) r.times_error = GetLastError();
    else { r.kernel = ft(k); r.user = ft(u); }
    if (!QueryThreadCycleTime(thread, &r.cycles)) r.cycles_error = GetLastError();
    r.after = qpc() - origin;
    return r;
}
struct Profile {
    DWORD query_error{}, enable_error{ERROR_NOT_SUPPORTED}, read_before_error{}, read_after_error{}, disable_error{};
    BOOLEAN previously_enabled{};
    HANDLE handle{};
    PERFORMANCE_DATA before{}, after{};
    LONGLONG before_read_ticks{}, after_read_ticks{};
    void begin() {
        query_error = QueryThreadProfiling(GetCurrentThread(), &previously_enabled);
        if (!query_error && previously_enabled) { enable_error = ERROR_ALREADY_EXISTS; return; }
        enable_error = EnableThreadProfiling(GetCurrentThread(), THREAD_PROFILING_FLAG_DISPATCH, 0, &handle);
        if (!enable_error) {
            before.Size = sizeof(before); before.Version = PERFORMANCE_DATA_VERSION;
            const auto started = qpc();
            read_before_error = ReadThreadProfilingData(handle, READ_THREAD_PROFILING_FLAG_DISPATCHING, &before);
            before_read_ticks = qpc() - started;
        }
    }
    void end() {
        if (!enable_error) {
            after.Size = sizeof(after); after.Version = PERFORMANCE_DATA_VERSION;
            const auto started = qpc();
            read_after_error = ReadThreadProfilingData(handle, READ_THREAD_PROFILING_FLAG_DISPATCHING, &after);
            after_read_ticks = qpc() - started;
            disable_error = DisableThreadProfiling(handle);
            handle = nullptr;
        }
    }
};
struct WctSample {
    LONGLONG begin{}, end{};
    DWORD error{}, dropped_foreign{}, dropped_unowned{}, node_count{};
    bool cycle{};
    struct Node { DWORD pid, tid, status, context_switches, wait_time_raw; };
    std::vector<Node> nodes;
    std::vector<DWORD> lock_types;
};
struct Run {
    const char* kind{};
    unsigned repeat{}, role{};
    HANDLE thread{}, ready{}, go{}, wait_object{};
    DWORD tid{}, wait_result{0xffffffff}, affinity_error{}, restore_affinity_error{};
    DWORD_PTR affinity{};
    std::atomic<bool> entered{false};
    LONGLONG enter{}, leave{}, queued{}, first_finished{}, second_started{}, second_finished{};
    Counter before{}, after{};
    Profile profile;
    std::vector<WctSample> wct;
    bool joined{};
};
static void cpu_for(unsigned ms) {
    const auto stop = qpc() + frequency * ms / 1000;
    unsigned long long x = 0x123456789abcdefULL;
    do {
        for (int i = 0; i < 2048; ++i) { x ^= x << 13; x ^= x >> 7; x ^= x << 17; }
        sink.store(x, std::memory_order_relaxed);
    } while (qpc() < stop);
}
static DWORD WINAPI work(void* raw) {
    auto& r = *static_cast<Run*>(raw);
    try {
        DWORD_PTR old_affinity{};
        if (r.affinity) {
            old_affinity = SetThreadAffinityMask(GetCurrentThread(), r.affinity);
            if (!old_affinity) r.affinity_error = GetLastError();
        }
        SetEvent(r.ready);
        check(WaitForSingleObject(r.go, 3000) == WAIT_OBJECT_0, "go_wait");
        // Start after the harness barrier: CPU accounting for that barrier is excluded.
        r.profile.begin();
        r.before = counter(GetCurrentThread());
        r.enter = qpc() - origin;
        r.entered.store(true, std::memory_order_release);
        switch (r.role) {
        case 0: cpu_for(160); break;
        case 1: Sleep(160); break;
        case 2: r.wait_result = WaitForSingleObject(r.wait_object, 2000); break;
        case 3:
            r.wait_result = WaitForSingleObject(r.wait_object, 2000);
            if (r.wait_result == WAIT_OBJECT_0) ReleaseMutex(r.wait_object);
            break;
        case 4: cpu_for(200); break;
        case 5:
            r.queued = qpc() - origin;
            cpu_for(160); // first job is running; second job is queued on this same thread.
            r.first_finished = qpc() - origin;
            r.second_started = qpc() - origin;
            cpu_for(12);
            r.second_finished = qpc() - origin;
            break;
        }
        r.leave = qpc() - origin;
        r.after = counter(GetCurrentThread());
        r.profile.end();
        if (old_affinity && !SetThreadAffinityMask(GetCurrentThread(), old_affinity)) r.restore_affinity_error = GetLastError();
        return 0;
    } catch (...) {
        r.profile.end();
        return 2;
    }
}

static WctSample sample(HWCT session, DWORD session_error, const Run& r, const std::vector<DWORD>& allow) {
    WctSample s{};
    s.begin = qpc() - origin;
    check(GetProcessIdOfThread(r.thread) == own_pid && GetThreadId(r.thread) == r.tid, "wct_ownership");
    if (!session) s.error = session_error;
    else {
        WAITCHAIN_NODE_INFO nodes[WCT_MAX_NODE_COUNT]{};
        DWORD count = WCT_MAX_NODE_COUNT;
        BOOL cycle = FALSE;
        // flags=0: no out-of-process traversal or COM callbacks.
        if (!GetThreadWaitChain(session, 0, 0, r.tid, &count, nodes, &cycle)) s.error = GetLastError();
        else {
            s.node_count = count; s.cycle = cycle != FALSE;
            for (DWORD i = 0; i < count; ++i) {
                if (nodes[i].ObjectType == WctThreadType) {
                    const auto& t = nodes[i].ThreadObject;
                    if (t.ProcessId != own_pid) { ++s.dropped_foreign; continue; }
                    if (std::find(allow.begin(), allow.end(), t.ThreadId) == allow.end()) { ++s.dropped_unowned; continue; }
                    s.nodes.push_back({t.ProcessId, t.ThreadId, static_cast<DWORD>(nodes[i].ObjectStatus), t.ContextSwitches, t.WaitTime});
                } else {
                    // Never read/copy/format LockObject.ObjectName.
                    s.lock_types.push_back(static_cast<DWORD>(nodes[i].ObjectType));
                }
            }
        }
    }
    s.end = qpc() - origin;
    return s;
}
static void create(Run& r, const char* kind, unsigned repeat, unsigned role, HANDLE object = nullptr, DWORD_PTR affinity = 0) {
    r.kind = kind; r.repeat = repeat; r.role = role; r.wait_object = object; r.affinity = affinity;
    r.ready = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    r.go = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    check(r.ready && r.go, "barrier_create");
    r.thread = CreateThread(nullptr, 0, work, &r, 0, &r.tid);
    check(r.thread && GetProcessIdOfThread(r.thread) == own_pid, "owned_create");
    check(WaitForSingleObject(r.ready, 3000) == WAIT_OBJECT_0, "ready_wait");
}
static void release_and_enter(Run& r) {
    SetEvent(r.go);
    const auto limit = qpc() + frequency * 3;
    while (!r.entered.load(std::memory_order_acquire) && qpc() < limit) Sleep(1);
    check(r.entered.load(std::memory_order_acquire), "enter_wait");
}
static void join(Run& r) {
    check(WaitForSingleObject(r.thread, 4000) == WAIT_OBJECT_0, "join_wait");
    DWORD exit{}; check(GetExitCodeThread(r.thread, &exit) && exit == 0, "thread_exit");
    r.joined = true;
    CloseHandle(r.thread); CloseHandle(r.go); CloseHandle(r.ready);
}
static void json_counter(const Counter& c) {
    std::cout << "{\"qpc_before\":" << c.before << ",\"qpc_after\":" << c.after
              << ",\"kernel_100ns\":" << c.kernel << ",\"user_100ns\":" << c.user << ",\"cycles\":" << c.cycles
              << ",\"times_error\":" << c.times_error << ",\"cycles_error\":" << c.cycles_error << "}";
}
static void json_run(const Run& r) {
    std::cout << "{\"type\":\"case\",\"kind\":\"" << r.kind << "\",\"repeat\":" << r.repeat << ",\"pid\":" << own_pid << ",\"tid\":" << r.tid
              << ",\"role\":" << r.role << ",\"enter\":" << r.enter << ",\"leave\":" << r.leave << ",\"joined\":" << (r.joined ? "true" : "false")
              << ",\"wait_result\":" << r.wait_result << ",\"affinity_requested\":" << (r.affinity ? "true" : "false")
              << ",\"affinity_error\":" << r.affinity_error << ",\"restore_affinity_error\":" << r.restore_affinity_error
              << ",\"queued\":" << r.queued << ",\"first_finished\":" << r.first_finished << ",\"second_started\":" << r.second_started << ",\"second_finished\":" << r.second_finished << ",\"before\":";
    json_counter(r.before); std::cout << ",\"after\":"; json_counter(r.after);
    const auto& p = r.profile;
    std::cout << ",\"profiling\":{\"query_error\":" << p.query_error << ",\"previously_enabled\":" << (p.previously_enabled ? "true" : "false")
              << ",\"enable_error\":" << p.enable_error << ",\"read_before_error\":" << p.read_before_error << ",\"read_after_error\":" << p.read_after_error << ",\"disable_error\":" << p.disable_error
              << ",\"context_switches_before\":" << p.before.ContextSwitchCount << ",\"context_switches_after\":" << p.after.ContextSwitchCount
              << ",\"wait_reason_bitmap_before\":" << p.before.WaitReasonBitMap << ",\"wait_reason_bitmap_after\":" << p.after.WaitReasonBitMap
              << ",\"cycle_time_before\":" << p.before.CycleTime << ",\"cycle_time_after\":" << p.after.CycleTime
              << ",\"retry_count_before\":" << p.before.RetryCount << ",\"retry_count_after\":" << p.after.RetryCount
              << ",\"before_read_ticks\":" << p.before_read_ticks << ",\"after_read_ticks\":" << p.after_read_ticks << "},\"wct\":[";
    bool comma = false;
    for (const auto& s : r.wct) {
        if (comma) std::cout << ','; comma = true;
        std::cout << "{\"qpc_begin\":" << s.begin << ",\"qpc_end\":" << s.end << ",\"error\":" << s.error << ",\"cycle\":" << (s.cycle ? "true" : "false")
                  << ",\"dropped_foreign\":" << s.dropped_foreign << ",\"dropped_unowned\":" << s.dropped_unowned << ",\"nodes\":[";
        bool node_comma = false;
        for (const auto& n : s.nodes) {
            if (node_comma) std::cout << ','; node_comma = true;
            std::cout << "{\"pid\":" << n.pid << ",\"tid\":" << n.tid << ",\"status\":" << n.status << ",\"context_switches_raw\":" << n.context_switches << ",\"wait_time_raw\":" << n.wait_time_raw << "}";
        }
        std::cout << "],\"lock_types\":[";
        for (size_t i = 0; i < s.lock_types.size(); ++i) { if (i) std::cout << ','; std::cout << s.lock_types[i]; }
        std::cout << "]}";
    }
    std::cout << "]}\n";
}

int main() {
    try {
        LARGE_INTEGER hz{}; check(QueryPerformanceFrequency(&hz) != FALSE, "frequency");
        frequency = hz.QuadPart; origin = qpc(); own_pid = GetCurrentProcessId(); controller_tid = GetCurrentThreadId();
        HANDLE token{}; TOKEN_ELEVATION elevation{}; DWORD needed{};
        check(OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token) != FALSE, "token_query_open");
        check(GetTokenInformation(token, TokenElevation, &elevation, sizeof(elevation), &needed) != FALSE, "token_query");
        CloseHandle(token);
        HWCT session = OpenThreadWaitChainSession(0, nullptr);
        const auto session_error = session ? 0 : GetLastError();
        DWORD_PTR process_mask{}, system_mask{};
        check(GetProcessAffinityMask(GetCurrentProcess(), &process_mask, &system_mask) != FALSE, "process_affinity_read");
        const auto one_cpu = process_mask & (~process_mask + 1);
        std::array<Run, 14> runs{};
        size_t n = 0;
        for (unsigned repeat = 1; repeat <= 2; ++repeat) {
            for (unsigned role = 0; role < 4; ++role) {
                const char* names[] = {"cpu", "sleep", "event_wait", "mutex_wait"};
                HANDLE object = role == 2 ? CreateEventW(nullptr, TRUE, FALSE, nullptr) : role == 3 ? CreateMutexW(nullptr, TRUE, nullptr) : nullptr;
                auto& r = runs[n++]; create(r, names[role], repeat, role, object); release_and_enter(r);
                const auto deadline = r.enter + frequency * 160 / 1000;
                for (unsigned i = 0; i < 3; ++i) {
                    Sleep(18);
                    r.wct.push_back(sample(session, session_error, r, {controller_tid, r.tid}));
                }
                if (role >= 2) {
                    while (qpc() - origin < deadline) Sleep(1);
                    if (role == 2) SetEvent(object); else ReleaseMutex(object);
                }
                join(r); if (object) CloseHandle(object);
            }
            auto& a = runs[n++]; auto& b = runs[n++];
            create(a, "cpu_contended_a", repeat, 4, nullptr, one_cpu);
            create(b, "cpu_contended_b", repeat, 4, nullptr, one_cpu);
            SetEvent(a.go); SetEvent(b.go);
            for (unsigned i = 0; i < 3; ++i) {
                Sleep(18);
                a.wct.push_back(sample(session, session_error, a, {controller_tid, a.tid, b.tid}));
                b.wct.push_back(sample(session, session_error, b, {controller_tid, a.tid, b.tid}));
            }
            join(a); join(b);
            auto& queue = runs[n++]; create(queue, "serial_queue", repeat, 5); release_and_enter(queue);
            for (unsigned i = 0; i < 3; ++i) { Sleep(18); queue.wct.push_back(sample(session, session_error, queue, {controller_tid, queue.tid})); }
            join(queue);
        }
        if (session) CloseThreadWaitChainSession(session);
        std::cout << "{\"type\":\"header\",\"schema\":1,\"pid\":" << own_pid << ",\"controller_tid\":" << controller_tid << ",\"qpc_frequency_hz\":" << frequency
                  << ",\"elevated_at_start\":" << (elevation.TokenIsElevated ? "true" : "false") << ",\"privilege_adjustments\":0,\"etw_sessions_started\":0,\"wct_open_error\":" << session_error << ",\"repeats\":2,\"capacity\":14}\n";
        for (size_t i = 0; i < n; ++i) json_run(runs[i]);
        std::cout << "{\"type\":\"footer\",\"normal_exit\":true,\"joined_threads\":" << n << ",\"cases\":" << n << ",\"wct_closed\":true}\n";
        return 0;
    } catch (const std::exception& error) {
        std::cerr << "fixture_error=" << error.what() << '\n';
        return 2;
    }
}
