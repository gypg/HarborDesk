// Offline runtime source; C# 5 / .NET Framework 4.x and PowerShell 7 compatible.
// Query-only Win32 imports. Window/input creation exists only in qa/NativeFixture.cs.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Threading;

namespace HarborDesk.TrayField {
    public sealed class Fault : Exception {
        public readonly string Code;
        public Fault(string code) : base("tray_observer_error") { Code = code; }
    }
    public static class Check {
        public static void That(bool ok, string code) { if (!ok) throw new Fault(code); }
        public static string Hash(string path) {
            using (FileStream file = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read)) {
                That(file.Length <= 268435456, "input_too_large");
                using (SHA256 sha = SHA256.Create())
                    return BitConverter.ToString(sha.ComputeHash(file)).Replace("-", "").ToLowerInvariant();
            }
        }
        public static string LocalFile(string path) {
            string full = Path.GetFullPath(path);
            That(!full.StartsWith(@"\\", StringComparison.Ordinal), "local_file_required");
            That(full.Substring(Path.GetPathRoot(full).Length).IndexOf(':') < 0, "alternate_stream_path");
            uint drive = Native.GetDriveTypeW(Path.GetPathRoot(full));
            That(drive == 2 || drive == 3 || drive == 6, "local_file_required");
            string current = full;
            while (!String.IsNullOrEmpty(current)) {
                if (File.Exists(current) || Directory.Exists(current))
                    That((File.GetAttributes(current) & FileAttributes.ReparsePoint) == 0, "reparse_path");
                current = Path.GetDirectoryName(current);
            }
            That(File.Exists(full), "input_missing");
            return full;
        }
        public static bool EqualPath(string a, string b) { return String.Equals(a, b, StringComparison.OrdinalIgnoreCase); }
        public static string Fingerprint(string path) {
            using (FileStream file = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete)) {
                Native.FileInfo info;
                That(Native.GetFileInformationByHandle(file.SafeFileHandle.DangerousGetHandle(), out info), "native_query_failed");
                return info.volume + ":" + info.indexHigh + ":" + info.indexLow + ":" +
                    info.sizeHigh + ":" + info.sizeLow + ":" + info.write.high + ":" + info.write.low;
            }
        }
    }
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int left, top, right, bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct Gui {
        public uint size, flags;
        public IntPtr active, focus, capture, menu, move, caret;
        public Rect rect;
    }
    [StructLayout(LayoutKind.Sequential)] public struct MenuBar {
        public uint size;
        public Rect rect;
        public IntPtr menu, window;
        public uint flags;
    }
    [StructLayout(LayoutKind.Sequential)] public struct Msg {
        public IntPtr hwnd; public uint message; public UIntPtr wParam; public IntPtr lParam;
        public uint time; public int x, y; public uint reserved;
    }
    public static class Native {
        [StructLayout(LayoutKind.Sequential)] public struct FileTime { public uint low, high; }
        [StructLayout(LayoutKind.Sequential)] public struct FileInfo {
            public uint attributes; public FileTime creation, access, write;
            public uint volume, sizeHigh, sizeLow, links, indexHigh, indexLow;
        }
        public delegate bool EnumProc(IntPtr hwnd, IntPtr value);
        public delegate void EventProc(IntPtr hook, uint id, IntPtr hwnd, int obj, int child, uint tid, uint time);
        [DllImport("kernel32.dll", CharSet=CharSet.Unicode)] public static extern uint GetDriveTypeW(string root);
        [DllImport("kernel32.dll")] public static extern IntPtr OpenProcess(uint access, bool inherit, uint pid);
        [DllImport("kernel32.dll")] public static extern bool CloseHandle(IntPtr handle);
        [DllImport("kernel32.dll")] public static extern uint WaitForSingleObject(IntPtr handle, uint ms);
        [DllImport("kernel32.dll")] public static extern uint GetProcessId(IntPtr handle);
        [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
        [DllImport("kernel32.dll")] public static extern bool GetProcessTimes(IntPtr h, out FileTime a, out FileTime b, out FileTime c, out FileTime d);
        [DllImport("kernel32.dll", CharSet=CharSet.Unicode)] public static extern bool QueryFullProcessImageNameW(IntPtr h, uint flags, StringBuilder text, ref uint length);
        [DllImport("kernel32.dll")] public static extern bool GetFileInformationByHandle(IntPtr h, out FileInfo info);
        [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
        [DllImport("user32.dll")] public static extern IntPtr GetShellWindow();
        [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
        [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassNameW(IntPtr hwnd, StringBuilder text, int length);
        [DllImport("user32.dll")] public static extern IntPtr GetParent(IntPtr hwnd);
        [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
        [DllImport("user32.dll")] public static extern bool GetGUIThreadInfo(uint tid, ref Gui info);
        [DllImport("user32.dll")] public static extern bool GetMenuBarInfo(IntPtr hwnd, int obj, int item, ref MenuBar info);
        [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc proc, IntPtr value);
        [DllImport("user32.dll")] public static extern IntPtr GetThreadDesktop(uint tid);
        [DllImport("user32.dll")] public static extern IntPtr OpenInputDesktop(uint flags, bool inherit, uint access);
        [DllImport("user32.dll")] public static extern bool CloseDesktop(IntPtr desktop);
        [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern bool GetUserObjectInformationW(IntPtr h, int index, StringBuilder text, uint bytes, out uint needed);
        [DllImport("user32.dll")] public static extern IntPtr SetWinEventHook(uint first, uint last, IntPtr module, EventProc proc, uint pid, uint tid, uint flags);
        [DllImport("user32.dll")] public static extern bool UnhookWinEvent(IntPtr hook);
        [DllImport("user32.dll")] public static extern bool PeekMessageW(out Msg msg, IntPtr hwnd, uint first, uint last, uint remove);
        [DllImport("user32.dll")] public static extern bool TranslateMessage(ref Msg msg);
        [DllImport("user32.dll")] public static extern IntPtr DispatchMessageW(ref Msg msg);
        public static Gui ThreadGui(uint thread) {
            Gui g = new Gui(); g.size = (uint)Marshal.SizeOf(typeof(Gui));
            Check.That(GetGUIThreadInfo(thread, ref g), "native_query_failed"); return g;
        }
        public static string DesktopName(IntPtr h) {
            StringBuilder s = new StringBuilder(512); uint needed;
            Check.That(h != IntPtr.Zero && GetUserObjectInformationW(h, 2, s, 1024, out needed), "native_query_failed");
            return s.ToString();
        }
        public static string InputDesktop() {
            IntPtr h = OpenInputDesktop(0, false, 1);
            Check.That(h != IntPtr.Zero, "native_query_failed");
            try { return DesktopName(h); } finally { CloseDesktop(h); }
        }
    }
    public sealed class Window {
        public IntPtr Hwnd; public uint Tid, Pid; public string Class;
        public string Key { get { return Hwnd.ToInt64() + ":" + Tid + ":" + Pid + ":" + Class; } }
        public static Window Read(IntPtr hwnd) {
            if (hwnd == IntPtr.Zero) return null;
            uint pid; uint tid = Native.GetWindowThreadProcessId(hwnd, out pid);
            StringBuilder s = new StringBuilder(256);
            if (tid == 0 || Native.GetClassNameW(hwnd, s, 256) == 0) return null;
            return new Window { Hwnd=hwnd, Tid=tid, Pid=pid, Class=s.ToString() };
        }
    }
    public sealed class Menu {
        public string Kind = "none", Owner = "unknown", Token;
        public Menu() {}
        public Menu(string kind, string owner, string token) { Kind=kind; Owner=owner; Token=token; }
    }
    public static class Queries {
        static readonly HashSet<string> TrayClasses = new HashSet<string>(new string[] {
            "TrayNotifyWnd", "NotifyIconOverflowWindow", "TopLevelWindowForOverflowXamlIsland" });
        public static string TrayKey(IntPtr hwnd, uint shellPid) {
            HashSet<IntPtr> visited = new HashSet<IntPtr>(); StringBuilder key = new StringBuilder();
            while (hwnd != IntPtr.Zero && visited.Count < 16 && visited.Add(hwnd)) {
                Window w = Window.Read(hwnd);
                if (w == null || w.Pid != shellPid) return null;
                key.Append(w.Key).Append("/");
                if (TrayClasses.Contains(w.Class)) return key.ToString();
                hwnd = Native.GetParent(hwnd);
            }
            return null;
        }
        public static List<Window> Popups() {
            List<Window> found = new List<Window>();
            Native.EnumProc visit = delegate(IntPtr hwnd, IntPtr _) {
                Window w = Window.Read(hwnd);
                if (w != null && w.Class == "#32768" && Native.IsWindowVisible(hwnd)) found.Add(w);
                return true;
            };
            Check.That(Native.EnumWindows(visit, IntPtr.Zero), "native_query_failed");
            GC.KeepAlive(visit); return found;
        }
        public static Menu Inspect(Gui foreground, List<Window> popups, uint center, uint selected, uint shell) {
            if ((foreground.flags & 8) != 0) return new Menu("system", "unknown", null);
            if (popups.Count == 0) return new Menu((foreground.flags & 0x14) != 0 ? "unobservable" : "none", "unknown", null);
            Menu first = null; bool ambiguous = false;
            foreach (Window popup in popups) {
                Gui g;
                try { g = Native.ThreadGui(popup.Tid); }
                catch (Fault) { ambiguous = true; continue; }
                if ((g.flags & 8) != 0) return new Menu("system", "unknown", null);
                Window owner = Window.Read(g.menu);
                MenuBar p = new MenuBar(), s = new MenuBar();
                p.size = s.size = (uint)Marshal.SizeOf(typeof(MenuBar));
                if (owner != null && Native.GetMenuBarInfo(popup.Hwnd, -4, 0, ref p) &&
                    Native.GetMenuBarInfo(owner.Hwnd, -1, 0, ref s) && p.menu != IntPtr.Zero && p.menu == s.menu)
                    return new Menu("system", "unknown", null);
                string role = "unknown";
                if (owner != null && owner.Pid == popup.Pid && owner.Tid == popup.Tid && (g.flags & 0x10) != 0)
                    role = owner.Pid == selected ? "selected" : owner.Pid == center ? "candidate" : owner.Pid == shell ? "shell" : "other";
                if (role == "candidate" || role == "shell" || role == "other") return new Menu("popup", role, null);
                Menu current = new Menu("popup", role, owner == null ? null : owner.Key);
                if (first != null && first.Token != current.Token) ambiguous = true;
                if (role == "unknown") ambiguous = true;
                first = current;
            }
            return ambiguous || first == null ? new Menu("popup", "unknown", null) : first;
        }
    }
    public sealed class Pin : IDisposable {
        IntPtr handle; string image, hash, fingerprint; ulong birth; uint pid;
        public uint Pid { get { return pid; } }
        public string Image { get { return image; } }
        public bool ClosedOK = true;
        static string PathOf(IntPtr h, out ulong born, out uint actualPid) {
            Native.FileTime a,b,c,d;
            Check.That(Native.GetProcessTimes(h, out a, out b, out c, out d), "native_query_failed");
            StringBuilder s = new StringBuilder(32768); uint length = 32768;
            Check.That(Native.QueryFullProcessImageNameW(h, 0, s, ref length), "native_query_failed");
            born = ((ulong)a.high << 32) | a.low; actualPid = Native.GetProcessId(h);
            return Check.LocalFile(s.ToString());
        }
        public Pin(uint expectedPid, string expectedPath, string expectedHash, string mismatch) {
            handle = Native.OpenProcess(0x101000, false, expectedPid);
            Check.That(handle != IntPtr.Zero, "native_handle_failed");
            try {
                Check.That(Native.WaitForSingleObject(handle, 0) == 258, "process_exited");
                image = PathOf(handle, out birth, out pid);
                string before = Check.Fingerprint(image); hash = Check.Hash(image); fingerprint = Check.Fingerprint(image);
                Check.That(before == fingerprint, "image_changed");
                Check.That(pid == expectedPid && birth > 0, mismatch);
                if (expectedPath != null) Check.That(Check.EqualPath(image, expectedPath) && hash == expectedHash, mismatch);
                Check.That(State() == "ok", "identity_invalid");
            } catch { Dispose(); throw; }
        }
        public string State() {
            uint wait = Native.WaitForSingleObject(handle, 0);
            if (wait == 0) return "exited";
            if (wait != 258) return "unavailable";
            try {
                ulong currentBirth; uint currentPid;
                string current = PathOf(handle, out currentBirth, out currentPid);
                if (currentBirth != birth || currentPid != pid) return "pid_reused";
                if (!Check.EqualPath(image, current) || fingerprint != Check.Fingerprint(image)) return "image_changed";
                return "ok";
            } catch { return "unavailable"; }
        }
        public void Dispose() {
            if (handle != IntPtr.Zero) { ClosedOK = Native.CloseHandle(handle) && ClosedOK; handle = IntPtr.Zero; }
        }
    }
    public sealed class Sample {
        public double At;
        public bool Center, Readable = true;
        public string Tray, Focus;
        public Menu Menu = new Menu();
        public string[] Identities = new string[] { "ok", "ok", "ok" };
    }
    public sealed class Sequence {
        public string Stage = "center", Reason;
        double last = -1, lastTray, returnSince = -1;
        string tray, token;
        bool uncertain;
        public readonly Dictionary<string, bool> Seen = new Dictionary<string, bool> {
            {"control_center", false}, {"shell_tray_focus", false}, {"native_popup", false},
            {"selected_process_menu_owner", false}, {"menu_disappeared", false}, {"focus_returned", false} };
        readonly List<Dictionary<string, object>> transitions = new List<Dictionary<string, object>>();
        public string[] IdentityStates;
        public bool Done { get { return Reason != null || Stage == "complete"; } }
        void Mark(string name, double at) {
            Seen[name] = true;
            transitions.Add(new Dictionary<string, object> { {"step", name}, {"elapsed_ms", (long)Math.Max(0, Math.Round(at * 1000))} });
        }
        public void Feed(Sample s) {
            if (Done) return;
            if (Double.IsNaN(s.At) || Double.IsInfinity(s.At) || s.At < 0 || s.At < last) { Reason="nonmonotonic_observation"; return; }
            last = s.At;
            if (s.Identities == null || s.Identities.Length != 3) { Reason="invalid_observation"; return; }
            foreach (string state in s.Identities) {
                if (state != "ok" && state != "exited" && state != "pid_reused" && state != "image_changed" && state != "unavailable") { Reason="invalid_observation"; return; }
                if (state != "ok") { IdentityStates = s.Identities; Reason="identity_invalid"; return; }
            }
            if (!s.Readable) { Reason="observation_gap"; return; }
            Menu m = s.Menu;
            if (m == null || (m.Kind != "none" && m.Kind != "popup" && m.Kind != "system" && m.Kind != "unobservable") ||
                (m.Owner != "unknown" && m.Owner != "selected" && m.Owner != "candidate" && m.Owner != "shell" && m.Owner != "other")) { Reason="invalid_observation"; return; }
            if (Stage == "center") {
                if (s.Center && m.Kind == "none") { Mark("control_center", s.At); Stage="tray"; }
                return;
            }
            if (m.Kind == "system") { Reason="system_menu_rejected"; return; }
            if (m.Kind != "none" && (m.Owner == "candidate" || m.Owner == "shell" || m.Owner == "other")) { Reason="wrong_menu_owner"; return; }
            if (Stage == "tray") {
                if (m.Kind != "none") { Reason="menu_before_tray"; return; }
                if (s.Tray != null) { tray=s.Tray; lastTray=s.At; Mark("shell_tray_focus", s.At); Stage="menu"; }
            } else if (Stage == "menu") {
                if (m.Kind == "none") { if (s.Tray != null) { tray=s.Tray; lastTray=s.At; } return; }
                if (s.At-lastTray > 2) { Reason="stale_tray_transition"; return; }
                if (m.Kind == "unobservable") { uncertain=true; return; }
                token=m.Token; Mark("native_popup", s.At);
                if (m.Owner == "selected" && token != null) Seen["selected_process_menu_owner"]=true;
                else uncertain=true;
                Stage="dismiss";
            } else if (Stage == "dismiss") {
                if (m.Kind == "none") { Mark("menu_disappeared", s.At); Stage="return"; return; }
                if (m.Owner == "selected" && token != null && m.Token != null && token != m.Token) { Reason="menu_owner_changed"; return; }
                if (m.Owner != "selected" || m.Kind != "popup") uncertain=true;
            } else if (Stage == "return") {
                if (m.Kind != "none") { Reason="menu_reopened_before_focus_return"; return; }
                if (s.Tray == tray && s.Focus == tray) {
                    if (returnSince < 0) returnSince=s.At;
                    else if (s.At-returnSince >= .15) { Mark("focus_returned", s.At); Stage="complete"; }
                } else returnSince=-1;
            }
        }
        public Dictionary<string, object> Report() {
            List<string> pending = new List<string>(new string[] { "correct_third_party_menu", "escape_key_used", "focus_restored" });
            if (uncertain || !Seen["selected_process_menu_owner"]) pending.Add("third_party_menu_ownership");
            return new Dictionary<string, object> {
                {"result", Reason != null ? "rejected" : Stage == "complete" ? "pending_field_confirmation" : "incomplete"},
                {"reason", Reason}, {"sequence_complete", Stage == "complete"}, {"observed", Seen},
                {"owner_ambiguous", uncertain}, {"identity_states_at_rejection", IdentityStates},
                {"escape_observed", null}, {"field_status", "not_tested"},
                {"field_values", new Dictionary<string, object> { {"third_party_item_selected", null}, {"application_menu_opened", null}, {"escape_restored_focus", null} }},
                {"operator_confirmation", new Dictionary<string, object> { {"correct_third_party_menu", null}, {"escape_key_used", null}, {"focus_restored", null} }},
                {"awaiting_operator_confirmation", pending}, {"transitions", transitions} };
        }
    }
    public sealed class EventBuffer {
        readonly List<uint> events = new List<uint>(); bool overflow;
        public void Add(uint id) { if (events.Count >= 512) overflow=true; else events.Add(id); }
        public void Drain() {
            Check.That(!overflow, "event_overflow");
            bool start=events.Contains(6), end=events.Contains(7); events.Clear();
            Check.That(!(start && end), "observation_gap");
        }
    }
    public sealed class Source : IDisposable {
        readonly List<Pin> pins = new List<Pin>();
        readonly EventBuffer events = new EventBuffer();
        Native.EventProc callback; IntPtr hook; string desktop;
        public bool CleanupOK = true;
        public readonly Dictionary<string, object> IdentityChecks = new Dictionary<string, object> {
            {"control_center_process_matches", null}, {"third_party_process_matches", null}, {"shell_process_pinned", null} };
        public void Start(string exe, string sha, uint center, string thirdExe, string thirdSha, uint third) {
            desktop=Native.DesktopName(Native.GetThreadDesktop(Native.GetCurrentThreadId()));
            Check.That(Native.InputDesktop() == desktop, "input_desktop_changed");
            pins.Add(new Pin(center, exe, sha, "candidate_process_mismatch")); IdentityChecks["control_center_process_matches"]=true;
            pins.Add(new Pin(third, thirdExe, thirdSha, "third_party_process_mismatch")); IdentityChecks["third_party_process_matches"]=true;
            Window shell=Window.Read(Native.GetShellWindow()); Check.That(shell != null, "shell_unavailable");
            Check.That(shell.Pid != center && shell.Pid != third && center != third, "same_process_roles");
            pins.Add(new Pin(shell.Pid, null, null, "shell_unavailable"));
            Check.That(String.Equals(Path.GetFileName(pins[2].Image), "explorer.exe", StringComparison.OrdinalIgnoreCase), "shell_unavailable");
            string name=Path.GetFileName(thirdExe).ToLowerInvariant();
            string windows=Path.GetFullPath(Environment.GetFolderPath(Environment.SpecialFolder.Windows)).TrimEnd('\\') + "\\";
            Check.That(!thirdExe.StartsWith(windows, StringComparison.OrdinalIgnoreCase) &&
                Array.IndexOf(new string[] { "explorer.exe", "shellexperiencehost.exe", "startmenuexperiencehost.exe", "searchhost.exe", "searchapp.exe", "applicationframehost.exe", "runtimebroker.exe", "svchost.exe", "rundll32.exe", "dllhost.exe" }, name) < 0, "system_process_not_third_party");
            IdentityChecks["shell_process_pinned"]=true;
            callback=delegate(IntPtr h, uint id, IntPtr w, int o, int c, uint t, uint at) { events.Add(id); };
            hook=Native.SetWinEventHook(3, 7, IntPtr.Zero, callback, 0, 0, 2);
            Check.That(hook != IntPtr.Zero, "hook_failed");
        }
        public Sample Read(double at) {
            Check.That(Native.InputDesktop() == desktop, "input_desktop_changed");
            Msg msg; int count=0;
            while (Native.PeekMessageW(out msg, IntPtr.Zero, 0, 0, 1)) {
                Check.That(++count <= 512, "event_overflow"); Check.That(msg.message != 0x12, "observation_gap");
                Native.TranslateMessage(ref msg); Native.DispatchMessageW(ref msg);
            }
            events.Drain();
            string[] states=new string[3]; for (int i=0; i<3; i++) states[i]=pins[i].State();
            Gui gui=Native.ThreadGui(0); Window foreground=Window.Read(Native.GetForegroundWindow());
            string focus=Queries.TrayKey(gui.focus, pins[2].Pid);
            Menu menu=Queries.Inspect(gui, Queries.Popups(), pins[0].Pid, pins[1].Pid, pins[2].Pid);
            for (int i=0; i<3; i++) { string state=pins[i].State(); if (states[i] == "ok") states[i]=state; }
            Check.That(Native.InputDesktop() == desktop, "input_desktop_changed");
            return new Sample { At=at, Center=foreground != null && foreground.Pid == pins[0].Pid && foreground.Class == "HarborDesk.ControlCenter.v1",
                Tray=focus, Focus=focus, Menu=menu, Identities=states };
        }
        public void Dispose() {
            if (hook != IntPtr.Zero) {
                try { CleanupOK=Native.UnhookWinEvent(hook) && CleanupOK; }
                catch { CleanupOK=false; }
                finally { hook=IntPtr.Zero; }
            }
            for (int i=pins.Count-1; i>=0; i--) {
                try { pins[i].Dispose(); CleanupOK=pins[i].ClosedOK && CleanupOK; }
                catch { CleanupOK=false; }
            }
            GC.KeepAlive(callback);
        }
    }
    public static class Observer {
        public static Dictionary<string, object> Run(string exe, string sha, uint center, string thirdExe, string thirdSha, uint third, int seconds) {
            Check.That(seconds >= 1 && seconds <= 300, "invalid_seconds");
            Sequence sequence=new Sequence(); Source source=new Source(); Stopwatch watch=Stopwatch.StartNew(); string error=null;
            try {
                source.Start(exe, sha, center, thirdExe, thirdSha, third);
                while (!sequence.Done && watch.Elapsed.TotalSeconds < seconds) {
                    sequence.Feed(source.Read(watch.Elapsed.TotalSeconds));
                    if (!sequence.Done) Thread.Sleep(Math.Min(50, Math.Max(0, seconds*1000-(int)watch.ElapsedMilliseconds)));
                }
            } catch (Fault e) { error=e.Code; }
              catch (IOException) { error="io_error"; }
              catch (UnauthorizedAccessException) { error="access_denied"; }
              catch { error="native_query_failed"; }
            finally { source.Dispose(); }
            Dictionary<string, object> report=sequence.Report();
            report["cleanup_ok"]=source.CleanupOK; report["elapsed_ms"]=watch.ElapsedMilliseconds;
            report["process_identity_checks"]=source.IdentityChecks;
            if (error != null || !source.CleanupOK) { report["result"]="error"; report["reason"]=error ?? "hook_cleanup_failed"; }
            else if (!sequence.Done) report["reason"]="observation_timeout";
            return report;
        }
    }
}
