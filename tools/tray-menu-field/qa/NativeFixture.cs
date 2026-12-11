// QA ONLY. These window/menu APIs are never loaded by Observe-TrayMenu.ps1.
namespace HarborDesk.TrayField.QA {
    using System;
    using System.Collections.Generic;
    using System.Diagnostics;
    using System.Runtime.InteropServices;
    using System.Threading;
    public static class Fixture {
        delegate IntPtr WndProc(IntPtr h, uint msg, UIntPtr wp, IntPtr lp);
        [StructLayout(LayoutKind.Sequential,CharSet=CharSet.Unicode)] struct Wc {
            public uint size,style; public WndProc proc; public int clsExtra,wndExtra;
            public IntPtr instance,icon,cursor,brush; public string menu,name; public IntPtr small;
        }
        [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern IntPtr OpenDesktopW(string name,uint flags,bool inherit,uint access);
        [DllImport("user32.dll")] static extern bool SetThreadDesktop(IntPtr desktop);
        [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern ushort RegisterClassExW(ref Wc wc);
        [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern IntPtr CreateWindowExW(uint ex,string cls,string title,uint style,int x,int y,int width,int height,IntPtr parent,IntPtr menu,IntPtr instance,IntPtr param);
        [DllImport("user32.dll")] static extern IntPtr DefWindowProcW(IntPtr h,uint msg,UIntPtr wp,IntPtr lp);
        [DllImport("user32.dll")] static extern IntPtr SetActiveWindow(IntPtr h);
        [DllImport("user32.dll")] static extern IntPtr SetFocus(IntPtr h);
        [DllImport("user32.dll")] static extern UIntPtr SetTimer(IntPtr h,UIntPtr id,uint ms,IntPtr proc);
        [DllImport("user32.dll")] static extern bool KillTimer(IntPtr h,UIntPtr id);
        [DllImport("user32.dll")] static extern IntPtr CreatePopupMenu();
        [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern bool AppendMenuW(IntPtr menu,uint flags,UIntPtr id,string label);
        [DllImport("user32.dll")] static extern bool DestroyMenu(IntPtr menu);
        [DllImport("user32.dll")] static extern bool TrackPopupMenuEx(IntPtr menu,uint flags,int x,int y,IntPtr owner,IntPtr rect);
        [DllImport("user32.dll")] static extern bool EndMenu();
        [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr h,uint msg,UIntPtr wp,IntPtr lp);
        [DllImport("user32.dll")] static extern IntPtr SendMessageW(IntPtr h,uint msg,UIntPtr wp,IntPtr lp);
        [DllImport("user32.dll")] static extern IntPtr GetSystemMenu(IntPtr owner,bool revert);
        [DllImport("kernel32.dll",CharSet=CharSet.Unicode)] static extern IntPtr GetModuleHandleW(string name);
        static void Need(bool ok,string name) { if(!ok) throw new Fault("fixture_"+name); }
        static volatile string stage="initial";
        static Delegate[] roots;
        public static Dictionary<string,object> Run() {
            IntPtr foreground=Native.GetForegroundWindow(); string input=Native.InputDesktop();
            string desktopName=Environment.GetEnvironmentVariable("HARBOR_TRAY_QA_DESKTOP");
            Need(!String.IsNullOrEmpty(desktopName) && desktopName.StartsWith("HarborTrayFixture-",StringComparison.Ordinal),"parent_desktop_required");
            IntPtr desktop=OpenDesktopW(desktopName,0,false,0x10000000);
            Need(desktop != IntPtr.Zero,"desktop_create");
            Dictionary<string,object> result=null; Exception error=null;
            Thread worker=new Thread(delegate() { try { result=OnDesktop(desktop); } catch(Exception e) { error=e; } });
            worker.IsBackground=true; worker.SetApartmentState(ApartmentState.STA);
            bool joined=false;
            try {
                worker.Start(); Stopwatch limit=Stopwatch.StartNew();
                // Keep this host's own message queue serviced while the isolated
                // UI thread tears down. No window on the input desktop is operated.
                while(!(joined=worker.Join(10)) && limit.ElapsedMilliseconds < 15000) {
                    Msg own; int count=0;
                    while(Native.PeekMessageW(out own,IntPtr.Zero,0,0,1)) {
                        Need(++count <= 512,"host_message_flood");
                        Native.TranslateMessage(ref own); Native.DispatchMessageW(ref own);
                    }
                }
            }
            finally { GC.KeepAlive(roots); }
            Need(joined,"deadline_"+stage);
            Need(Native.InputDesktop() == input && Native.GetForegroundWindow() == foreground,"physical_context_unchanged");
            if(error != null) throw error;
            // The parent owns the desktop and verifies zero windows after this
            // short-lived QA process exits, then closes its own desktop handle.
            // No field/runtime process follows this QA-only lifecycle.
            result["private_desktop_cleanup_pending_process_exit"]=true;
            result["physical_context_unchanged"]=true;
            return result;
        }
        static Dictionary<string,object> OnDesktop(IntPtr desktop) {
            Need(SetThreadDesktop(desktop),"thread_desktop");
            IntPtr instance=GetModuleHandleW(null),owner=IntPtr.Zero,tray=IntPtr.Zero,child=IntPtr.Zero,menu=IntPtr.Zero,hook=IntPtr.Zero;
            string suffix=Guid.NewGuid().ToString("N"),ownerClass="HarborTrayQA.Owner."+suffix,trayClass="TrayNotifyWnd";
            bool tearingDown=false; int starts=0,ends=0; Menu captured=null; Exception callbackError=null;
            uint tid=Native.GetCurrentThreadId(),pid=(uint)Process.GetCurrentProcess().Id;
            Native.EventProc callback=delegate(IntPtr h,uint id,IntPtr w,int o,int c,uint t,uint time) { if(id == 6) starts++; if(id == 7) ends++; };
            WndProc proc=delegate(IntPtr h,uint msg,UIntPtr wp,IntPtr lp) {
                if(tearingDown) return IntPtr.Zero;
                if((msg == 0x113 || msg == 0x8001) && h == owner) {
                    stage="menu_sample";
                    try { captured=Queries.Inspect(Native.ThreadGui(tid),Queries.Popups(),1,pid,2); }
                    catch(Exception e) { callbackError=e; }
                    EndMenu(); KillTimer(owner,(UIntPtr)1); return IntPtr.Zero;
                }
                return DefWindowProcW(h,msg,wp,lp);
            };
            try {
                stage="classes";
                Wc wc=new Wc(); wc.size=(uint)Marshal.SizeOf(typeof(Wc)); wc.proc=proc; wc.instance=instance; wc.name=ownerClass;
                Need(RegisterClassExW(ref wc) != 0,"owner_class");
                wc.name=trayClass; Need(RegisterClassExW(ref wc) != 0,"tray_class");
                owner=CreateWindowExW(0,ownerClass,"fixture-private-title",0x10cf0000,20,20,180,140,IntPtr.Zero,IntPtr.Zero,instance,IntPtr.Zero);
                tray=CreateWindowExW(0,trayClass,"fixture-private-icon",0x50000000,0,0,120,70,owner,IntPtr.Zero,instance,IntPtr.Zero);
                Need(owner != IntPtr.Zero && tray != IntPtr.Zero,"windows");
                child=CreateWindowExW(0,ownerClass,"fixture-private-data",0x50000000,0,0,80,20,tray,IntPtr.Zero,instance,IntPtr.Zero);
                Need(child != IntPtr.Zero,"focus_child"); SetActiveWindow(owner); SetFocus(child);
                string trayKey=Queries.TrayKey(Native.ThreadGui(tid).focus,pid); Need(trayKey != null,"tray_ancestry");
                Need(Queries.TrayKey(child,pid+1) == null,"wrong_tray_pid");
                hook=Native.SetWinEventHook(6,7,IntPtr.Zero,callback,pid,tid,0); Need(hook != IntPtr.Zero,"hook");
                menu=CreatePopupMenu(); Need(menu != IntPtr.Zero && AppendMenuW(menu,0,(UIntPtr)1,"fixture-private-menu"),"popup_create");
                Need(SetTimer(owner,(UIntPtr)1,350,IntPtr.Zero) != UIntPtr.Zero,"timer");
                stage="popup_track";
                using(Timer wake=new Timer(delegate(object _) { PostMessageW(owner,0x8001,UIntPtr.Zero,IntPtr.Zero); },null,700,Timeout.Infinite))
                    TrackPopupMenuEx(menu,0x180,30,50,owner,IntPtr.Zero);
                KillTimer(owner,(UIntPtr)1); stage="popup_closed";
                if(callbackError != null) throw callbackError;
                Need(captured != null && captured.Kind == "popup" && captured.Owner == "selected", "native_popup_owner");
                Menu nativeMenu=captured;
                Pump(150); Need(starts >= 1 && ends >= 1,"native_menu_events");
                Need(Queries.Popups().Count == 0,"popup_disappeared");
                SetFocus(child); Need(Queries.TrayKey(Native.ThreadGui(tid).focus,pid) == trayKey,"focus_return");
                Sequence sequence=new Sequence();
                sequence.Feed(new Sample { At=0,Center=true });
                sequence.Feed(new Sample { At=.1,Tray=trayKey,Focus=trayKey });
                sequence.Feed(new Sample { At=.2,Menu=nativeMenu });
                sequence.Feed(new Sample { At=.6 });
                sequence.Feed(new Sample { At=.7,Tray=trayKey,Focus=trayKey });
                sequence.Feed(new Sample { At=.9,Tray=trayKey,Focus=trayKey });
                Need(sequence.Stage == "complete" && (string)sequence.Report()["result"] == "pending_field_confirmation","fixture_pending");
                captured=null; SetActiveWindow(owner);
                IntPtr system=GetSystemMenu(owner,false); Need(system != IntPtr.Zero,"system_menu");
                Need(SetTimer(owner,(UIntPtr)1,350,IntPtr.Zero) != UIntPtr.Zero,"system_timer");
                stage="system_track";
                using(Timer wake=new Timer(delegate(object _) { PostMessageW(owner,0x8001,UIntPtr.Zero,IntPtr.Zero); },null,700,Timeout.Infinite))
                    SendMessageW(owner,0x112,(UIntPtr)0xf100,new IntPtr(32));
                KillTimer(owner,(UIntPtr)1); stage="system_closed";
                Pump(150);
                if(callbackError != null) throw callbackError;
                Need(captured != null && captured.Kind == "system","system_menu_rejected");
                // Public observer must reject an inactive desktop before touching a shell.
                stage="inactive_desktop_probe";
                Dictionary<string,object> rejected=Observer.Run("unused","unused",1,"unused","unused",2,1);
                Need((string)rejected["reason"] == "input_desktop_changed" && (bool)rejected["cleanup_ok"],"inactive_desktop_refused");
                return new Dictionary<string,object> {
                    {"fixture_only",true}, {"field_status","not_tested"}, {"native_popup_owner",true},
                    {"native_menu_events",true}, {"native_popup_disappeared",true}, {"exact_tray_focus_return",true},
                    {"wrong_tray_pid_rejected",true}, {"system_menu_rejected",true}, {"inactive_desktop_refused",true},
                    {"fixture_sequence",sequence.Report()}, {"sequence_clock","synthetic_contract_from_native_checks"},
                    {"escape_simulated",false}, {"dismissal","fixture_EndMenu_not_Esc"} };
            } finally {
                stage="cleanup_unhook";
                if(hook != IntPtr.Zero) Need(Native.UnhookWinEvent(hook),"unhook");
                stage="cleanup_windows"; tearingDown=true;
                SetFocus(IntPtr.Zero);
                if(owner != IntPtr.Zero) KillTimer(owner,(UIntPtr)1);
                if(menu != IntPtr.Zero) DestroyMenu(menu);
                // A dedicated UI thread owns these fixture windows. Let its
                // QA process exit release them; the external parent checks the
                // desktop is empty after process exit and closes its own handle.
                roots=new Delegate[] { proc,callback };
                stage="finished";
            }
        }
        static void Pump(int ms) {
            Stopwatch watch=Stopwatch.StartNew(); Msg msg;
            while(watch.ElapsedMilliseconds < ms) {
                int count=0;
                while(Native.PeekMessageW(out msg,IntPtr.Zero,0,0,1)) {
                    Need(++count <= 512,"message_flood"); Native.TranslateMessage(ref msg); Native.DispatchMessageW(ref msg);
                }
                Thread.Sleep(10);
            }
        }
    }
}
