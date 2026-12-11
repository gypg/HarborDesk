namespace HarborDesk.TrayField.QA {
    using System;
    using System.Collections.Generic;
    using System.Diagnostics;
    using System.IO;
    using System.Reflection;
    using System.Runtime.InteropServices;
    public static class Contracts {
        static Sample S(double at, bool center, string tray, Menu menu) {
            return new Sample { At=at, Center=center, Tray=tray, Focus=tray, Menu=menu ?? new Menu() };
        }
        static Sequence Run(params Sample[] samples) {
            Sequence s=new Sequence(); foreach (Sample sample in samples) s.Feed(sample); return s;
        }
        static Sample[] Good(Menu menu) {
            return new Sample[] { S(0,true,null,null), S(.1,false,"private-token",null),
                S(.2,false,null,menu), S(.3,false,null,menu), S(.4,false,null,null),
                S(.5,false,"private-token",null), S(.7,false,"private-token",null) };
        }
        static void Expect(bool ok, string name, Dictionary<string, object> checks) {
            if (!ok) throw new Fault("qa_" + name); checks[name]=true;
        }
        public static Dictionary<string, object> RunAll() {
            Dictionary<string, object> checks=new Dictionary<string, object>();
            Menu selected=new Menu("popup","selected","private-owner");
            Sequence good=Run(Good(selected)); Dictionary<string,object> report=good.Report();
            Expect(good.Stage == "complete" && (string)report["result"] == "pending_field_confirmation", "complete_stays_pending", checks);
            Expect(report["escape_observed"] == null && (string)report["field_status"] == "not_tested", "no_escape_inference", checks);
            bool allNull=true;
            foreach (object v in ((Dictionary<string,object>)report["field_values"]).Values) allNull &= v == null;
            foreach (object v in ((Dictionary<string,object>)report["operator_confirmation"]).Values) allNull &= v == null;
            Expect(allNull, "field_and_confirmation_remain_null", checks);
            Expect(Run(Good(new Menu("system","selected","owner"))).Reason == "system_menu_rejected", "system_menu", checks);
            foreach (string owner in new string[] { "candidate", "shell", "other" })
                Expect(Run(Good(new Menu("popup",owner,"owner"))).Reason == "wrong_menu_owner", "wrong_owner_"+owner, checks);
            Sequence unknown=Run(Good(new Menu("popup","unknown",null)));
            Expect(unknown.Stage == "complete" && !unknown.Seen["selected_process_menu_owner"] && (bool)unknown.Report()["owner_ambiguous"], "ambiguous_owner_is_not_proof", checks);
            Expect(Run(Good(new Menu("unobservable","unknown",null))).Stage != "complete", "non_native_menu", checks);
            Expect(Run(S(0,true,null,null), S(.1,false,null,selected)).Reason == "menu_before_tray", "wrong_sequence", checks);
            Expect(Run(S(0,true,null,null), S(.1,false,"tray",null), S(3,false,null,selected)).Reason == "stale_tray_transition", "stale_focus", checks);
            Sequence swapped=Run(S(0,true,null,null), S(.1,false,"tray",null), S(.2,false,null,selected), S(.3,false,null,new Menu("popup","selected","new-owner")));
            Expect(swapped.Reason == "menu_owner_changed", "menu_owner_changed", checks);
            Sequence reopened=Run(S(0,true,null,null), S(.1,false,"tray",null), S(.2,false,null,selected), S(.3,false,null,null), S(.4,false,null,selected));
            Expect(reopened.Reason == "menu_reopened_before_focus_return", "menu_reopened", checks);
            Sample[] wrongTray=Good(selected); wrongTray[5].Tray=wrongTray[5].Focus="other-tray"; wrongTray[6].Tray=wrongTray[6].Focus="other-tray";
            Expect(Run(wrongTray).Stage != "complete", "exact_focus_return", checks);
            foreach (string state in new string[] { "exited", "pid_reused", "image_changed", "unavailable" }) {
                for (int role=0; role<3; role++) {
                    Sample bad=S(.3,false,null,null); bad.Identities[role]=state;
                    Expect(Run(S(0,true,null,null),bad).Reason == "identity_invalid", "identity_"+role+"_"+state, checks);
                }
            }
            Sample gap=S(0,false,null,null); gap.Readable=false;
            Expect(Run(gap).Reason == "observation_gap", "gap", checks);
            Expect(Run(S(1,false,null,null),S(0,false,null,null)).Reason == "nonmonotonic_observation", "clock_backwards", checks);
            Expect(Run(S(Double.NaN,false,null,null)).Reason == "nonmonotonic_observation", "clock_nan", checks);
            EventBuffer events=new EventBuffer(); events.Add(6); events.Add(7); bool caught=false;
            try { events.Drain(); } catch(Fault f) { caught=f.Code == "observation_gap"; }
            Expect(caught, "popup_between_snapshots", checks);
            events=new EventBuffer(); for(int i=0;i<513;i++) events.Add(3); caught=false;
            try { events.Drain(); } catch(Fault f) { caught=f.Code == "event_overflow"; }
            Expect(caught, "event_flood_bounded", checks);
            int ptr=IntPtr.Size;
            Expect(Marshal.SizeOf(typeof(Gui)) == (ptr == 8 ? 72 : 48) && Marshal.SizeOf(typeof(MenuBar)) == (ptr == 8 ? 48 : 32), "win32_abi", checks);
            HashSet<string> forbidden=new HashSet<string>(new string[] { "SendInput","SendMessageW","PostMessageW","SetCursorPos","SetForegroundWindow","SwitchDesktop","TrackPopupMenuEx","GetWindowTextW","GetMenuStringW","TerminateProcess" });
            bool queryOnly=true;
            foreach(MethodInfo method in typeof(Native).GetMethods()) if(forbidden.Contains(method.Name)) queryOnly=false;
            Expect(queryOnly, "runtime_has_no_input_or_title_imports", checks);
            using(Process self=Process.GetCurrentProcess()) {
                string image=self.MainModule.FileName, hash=Check.Hash(image);
                Pin pin=new Pin((uint)self.Id,image,hash,"candidate_process_mismatch");
                Expect(pin.State() == "ok", "real_process_identity", checks);
                pin.Dispose(); pin.Dispose();
                Expect(pin.ClosedOK, "pin_close_idempotent", checks);
                caught=false;
                try { using(Pin wrong=new Pin((uint)self.Id,image,new string('0',64),"candidate_process_mismatch")) {} }
                catch(Fault f) { caught=f.Code == "candidate_process_mismatch"; }
                Expect(caught, "real_process_wrong_hash", checks);
                Process child=null; Pin childPin=null;
                try {
                    ProcessStartInfo start=new ProcessStartInfo(image,"-NoLogo -NoProfile -NonInteractive -Command \"Start-Sleep -Seconds 2\"");
                    start.UseShellExecute=false; start.CreateNoWindow=true; start.WindowStyle=ProcessWindowStyle.Hidden;
                    child=Process.Start(start);
                    childPin=new Pin((uint)child.Id,image,hash,"candidate_process_mismatch");
                    Expect(childPin.State() == "ok", "real_child_alive", checks);
                    Expect(child.WaitForExit(10000) && childPin.State() == "exited", "real_child_exit_rejected", checks);
                } finally {
                    if(childPin != null) { childPin.Dispose(); Expect(childPin.ClosedOK,"real_child_handle_closed",checks); }
                    if(child != null) { if(!child.HasExited) { child.Kill(); child.WaitForExit(5000); } child.Dispose(); }
                }
            }
            return checks;
        }
    }
}
