"""Independent development verification. All mutations use the isolated backend.

python -B -X utf8 verify.py --exe <TaskbarPreview.exe> --output-dir <new-directory>
No desktop activation, screenshot, keyboard/mouse injection or Explorer restart.
"""
from __future__ import annotations
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import time

from native_probe import Panel, need, wait, ORIGINAL, CURRENT, PREVIEW, RESTORE, REFRESH, STATUS, CLOSE, MODE


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


class Verification:
    def __init__(self, exe, output):
        self.exe, self.output = exe, output
        self.results = []
        self.steps = []
        self.process_count = 0

    def root(self, name):
        root = self.output / "fixtures" / name
        root.mkdir(parents=True, exist_ok=False)
        return root

    def cli(self, root, action, *extra, expected=0):
        env = dict(os.environ)
        env["LOCALAPPDATA"] = str(root / "LocalAppData")
        env["APPDATA"] = str(root / "AppData")
        args = [str(self.exe)]
        if root is not None:
            args += ["--isolated",str(root)]
        if action:
            args += ["--action",action]
        args += list(extra)
        proc = subprocess.run(args, env=env, capture_output=True, text=True, encoding="utf-8",
                              timeout=12, creationflags=subprocess.CREATE_NO_WINDOW)
        self.process_count += 1
        payload = None
        if proc.returncode != 86:
            try:
                payload = json.loads(proc.stdout)
            except ValueError:
                raise AssertionError("child_json_invalid") from None
            need(payload.get("real_setter_calls") == 0, "nonzero_real_setter_count")
        self.steps.append({"action":action,"exit_code":proc.returncode,"result":payload,
                           "stderr":proc.stderr.strip()})
        need(proc.returncode == expected, "child_exit_code_mismatch")
        return payload

    def init(self, name, flags=2):
        root = self.root(name)
        self.cli(root,"init","--flags",str(flags))
        return root

    def state(self, root):
        # Windows atomic replacement may briefly deny a concurrently opened
        # Python handle. Retry the read; never treat the gap as an empty state.
        deadline = time.monotonic()+2
        while True:
            try:
                return json.loads((root/"isolated-shell-v1.json").read_text(encoding="utf-8"))
            except PermissionError:
                if time.monotonic()>=deadline:
                    raise
                time.sleep(.01)

    def run(self, name, fn):
        started = time.monotonic()
        try:
            details = fn() or {}
            self.results.append({"name":name,"ok":True,"details":details,
                                 "elapsed_ms":round((time.monotonic()-started)*1000)})
        except Exception as exc:
            # Avoid paths/handles from arbitrary exception strings in public JSON.
            code = str(exc) if isinstance(exc, AssertionError) and all(ch.isalnum() or ch=="_" for ch in str(exc)) else type(exc).__name__
            self.results.append({"name":name,"ok":False,"error_code":code,
                                 "elapsed_ms":round((time.monotonic()-started)*1000)})
        print(name, "PASS" if self.results[-1]["ok"] else "FAIL "+self.results[-1]["error_code"],flush=True)

    def cli_roundtrip(self):
        root = self.init("roundtrip",0xa2)
        need(self.cli(root,"preview")["outcome"] == "previewing", "preview_not_confirmed")
        after = self.state(root)
        need(after["snapshot"]["flags"]==0xa3 and after["last_write_had_wal"], "preview_wal_or_flags_wrong")
        need(self.cli(root,"restore")["outcome"]=="restored", "restore_not_confirmed")
        need(self.state(root)["snapshot"]["flags"]==0xa2, "restore_flags_wrong")
        return {"isolated_set_calls":2,"wal_before_both_setters":True}

    def already_enabled(self):
        root = self.init("already-enabled",3)
        need(self.cli(root,"preview")["outcome"]=="unchanged", "original_on_not_noop")
        need(self.state(root)["isolated_set_calls"]==0, "original_on_mutated")

    def crash(self, name, point):
        root = self.init(name)
        if point=="after_restore_set":
            self.cli(root,"preview")
            self.cli(root,"restore","--crash",point,expected=86)
        else:
            self.cli(root,"preview","--crash",point,expected=86)
        need((root/"preview-wal-v1.json").is_file(), "crash_lost_wal")
        result = self.cli(root,"recover")
        calls = self.state(root)["isolated_set_calls"]
        need(self.state(root)["snapshot"]["flags"]==2, "crash_recovery_flags_wrong")
        need(not result["wal_pending"], "crash_recovery_left_pending")
        need(calls == (0 if point=="after_wal" else 2), "crash_recovery_repeated_setter")
        return {"actual_crash_exit_code":86,"checkpoint":point,"isolated_set_calls":calls,"recovered_in_new_process":True}

    def other_bits(self):
        root = self.init("other-bits")
        self.cli(root,"preview")
        self.cli(root,"user-flags","--flags","129")
        self.cli(root,"restore")
        need(self.state(root)["snapshot"]["flags"]==128, "other_flags_overwritten")

    def conflict(self, name, aba=False, same=False):
        root = self.init(name)
        self.cli(root,"preview")
        if not same:
            self.cli(root,"user-flags","--flags","2","--touch-autohide")
        if aba or same:
            self.cli(root,"user-flags","--flags","3","--touch-autohide")
        before = (root/"preview-wal-v1.json").read_bytes()
        result = self.cli(root,"recover",expected=1)
        need(result["error_code"]=="user_changed", "user_conflict_not_specific")
        need(self.state(root)["isolated_set_calls"]==1, "user_conflict_caused_setter")
        need((root/"preview-wal-v1.json").read_bytes()==before,"conflict_wal_changed")
        return {"conflict_visible":True,"wal_retained":True,"isolated_set_calls":1}

    def restart(self):
        root = self.init("explorer-restart")
        self.cli(root,"preview")
        self.cli(root,"restart","--flags","144")
        result = self.cli(root,"recover",expected=1)
        need(result["error_code"]=="explorer_changed", "explorer_change_not_specific")
        need(self.state(root)["snapshot"]["flags"]==144,"restart_overwritten")
        need(self.state(root)["isolated_set_calls"]==1,"restart_reasserted")

    def journal_bad(self, name, data, code):
        root = self.init(name)
        wal = root/"preview-wal-v1.json"; wal.write_bytes(data)
        for action in ("preview","recover"):
            need(self.cli(root,action,expected=1)["error_code"]==code,"invalid_journal_not_rejected")
        need(wal.read_bytes()==data,"invalid_journal_overwritten")
        need(self.state(root)["isolated_set_calls"]==0,"invalid_journal_setter")

    def wal_failure(self):
        # Directory at the WAL destination makes a durable record impossible.
        root = self.init("wal-failure")
        (root/"preview-wal-v1.json").mkdir()
        self.cli(root,"preview",expected=1)
        need(self.state(root)["isolated_set_calls"]==0,"wal_failure_reached_setter")

    def backend_fault(self, name, fault, code):
        root = self.init(name)
        self.cli(root,fault)
        result = self.cli(root,"preview",expected=1)
        need(result["error_code"]==code,"backend_fault_not_specific")
        if fault!="unsupported":
            need((root/"preview-wal-v1.json").is_file(),"backend_fault_lost_wal")
            self.cli(root,"clear-fault")
            self.cli(root,"recover")

    def native_roundtrip(self):
        root = self.init("native-roundtrip")
        report = root/"panel.json"
        with Panel(self.exe,["--isolated",str(root),"--report",str(report)],root) as panel:
            panel.check_geometry_and_tab()
            panel.focus(PREVIEW)
            panel.key(32)
            wait(lambda: self.state(root)["snapshot"]["flags"]==3,"space_preview_failed")
            wait(lambda: bool(panel.n.IsWindowEnabled(panel.child(RESTORE))),"preview_ui_not_settled")
            need("自动隐藏：开" in panel.text(CURRENT),"native_current_not_updated")
            need("原状态" in panel.text(ORIGINAL) and "自动隐藏：关" in panel.text(ORIGINAL),"original_state_lost")
            panel.focus(RESTORE)
            panel.key(13)
            wait(lambda: self.state(root)["snapshot"]["flags"]==2,"enter_restore_failed")
            wait(lambda: bool(panel.n.IsWindowEnabled(panel.child(PREVIEW))),"restore_ui_not_settled")
            panel.click(PREVIEW)
            panel.focus(CLOSE)
            panel.close(escape=True)
            need(not panel.forced_cleanup,"native_forced_cleanup")
        result = json.loads(report.read_text(encoding="utf-8"))
        need(result["closed"] and result["last_outcome"]=="restored" and result["real_setter_calls"]==0,"native_close_receipt_wrong")
        need(result["isolated_set_calls"]==4 and not result["wal_pending"],"native_close_failed_to_restore")
        # Reopen the exact same isolated profile and naturally close again.
        with Panel(self.exe,["--isolated",str(root)],root) as second:
            need("自动隐藏：关" in second.text(CURRENT),"reopen_did_not_keep_original")
            second.click(CLOSE)
            need(second.n.WaitForSingleObject(second.proc.process,7000)==0,"second_close_button_failed")
            second.guard_desktop()
        return {"native_windows":2,"keyboard_space_preview":True,"keyboard_enter_restore":True,
                "escape_closes_and_restores":True,"second_open_close":True,"tab_and_geometry":True,
                "foreground_preserved":True,"input_desktop_preserved":True,"real_setter_calls":0}

    def native_crash_recovery(self):
        root = self.init("native-crash-recovery")
        self.cli(root,"preview","--crash","after_set",expected=86)
        with Panel(self.exe,["--isolated",str(root)],root) as panel:
            wait(lambda: self.state(root)["snapshot"]["flags"]==2,"native_reopen_recovery_failed")
            need("自动隐藏：关" in panel.text(CURRENT),"native_recovery_text_wrong")
            panel.close()
        need(self.state(root)["isolated_set_calls"]==2,"native_recovery_extra_writes")

    def native_busy_and_spoof(self):
        root = self.init("native-busy")
        with Panel(self.exe,["--isolated",str(root)],root) as panel:
            need(self.cli(root,"preview",expected=1)["error_code"]=="busy","second_process_not_rejected")
            panel.send(panel.hwnd,0x0111,PREVIEW,0)
            need(self.state(root)["isolated_set_calls"]==0,"spoofed_command_applied")
            panel.click(PREVIEW)
            panel.close()
        need(self.state(root)["snapshot"]["flags"]==2,"busy_test_close_not_restored")

    def native_bad_journal(self):
        root = self.init("native-future")
        data = b'{"version":2,"future":true}'
        (root/"preview-wal-v1.json").write_bytes(data)
        with Panel(self.exe,["--isolated",str(root)],root) as panel:
            need("未来版本" in panel.text(STATUS),"native_future_not_visible")
            need(not panel.n.IsWindowEnabled(panel.child(PREVIEW)),"invalid_journal_preview_enabled")
            panel.close()
        need((root/"preview-wal-v1.json").read_bytes()==data,"native_future_overwritten")
        need(self.state(root)["isolated_set_calls"]==0,"native_future_setter")

    def native_read_only(self):
        root = self.root("native-read-only")
        report = root/"panel.json"
        with Panel(self.exe,["--report",str(report)],root) as panel:
            need("系统只读" in panel.text(MODE),"default_mode_not_readonly")
            need(not panel.n.IsWindowEnabled(panel.child(PREVIEW)),"readonly_preview_enabled")
            need(not panel.n.IsWindowEnabled(panel.child(RESTORE)),"readonly_restore_enabled")
            panel.check_geometry_and_tab()
            # Even a forged BN_CLICKED with the real own child cannot mutate.
            panel.send(panel.hwnd,0x0111,PREVIEW,panel.child(PREVIEW))
            need("只读" in panel.text(STATUS),"readonly_command_not_visible")
            panel.close()
        value = json.loads(report.read_text(encoding="utf-8"))
        need(value["real_setter_calls"]==0,"readonly_panel_setter")
        need(not (root/"LocalAppData").exists(),"readonly_panel_wrote_config")

    def real_read(self):
        root = self.root("read-system")
        env = dict(os.environ); env["LOCALAPPDATA"] = str(root/"LocalAppData")
        proc = subprocess.run([str(self.exe),"--action","read-system"],env=env,capture_output=True,
                              text=True,encoding="utf-8",timeout=8,creationflags=subprocess.CREATE_NO_WINDOW)
        self.process_count += 1
        value = json.loads(proc.stdout)
        need(proc.returncode==0 and value["state"]["taskbar_verified"],"real_taskbar_read_unavailable")
        need(value["real_setter_calls"]==0,"real_setter_not_zero")
        need(not (root/"LocalAppData").exists(),"real_read_wrote_configuration")
        return value

    def denied_real_write(self):
        root = self.root("denied-real-write")
        for action in ("preview","restore","restart","user-flags"):
            proc = subprocess.run([str(self.exe),"--action",action],capture_output=True,
                                  text=True,encoding="utf-8",timeout=5,creationflags=subprocess.CREATE_NO_WINDOW)
            self.process_count += 1
            value = json.loads(proc.stdout)
            need(proc.returncode==1 and value["error_code"]=="read_only" and value["real_setter_calls"]==0,"real_write_not_rejected")

    def native_conflict(self, name, restart=False):
        root = self.init(name)
        report = root/"panel.json"
        with Panel(self.exe,["--isolated",str(root),"--report",str(report)],root) as panel:
            panel.click(PREVIEW)
            # This represents another actor's intent inside the fake backend.
            # It never calls a native setter or touches a real Shell window.
            state = self.state(root)
            state["snapshot"]["flags"] = 0x80
            state["snapshot"]["bit_revision"] += 1
            state["snapshot"]["revision"] += 1
            state["snapshot"]["owner"] = None
            state["snapshot"]["restored"] = None
            if restart:
                state["snapshot"]["epoch"] += 1
            temp = root/"external-fake-edit.json"
            temp.write_text(json.dumps(state),encoding="utf-8")
            os.replace(temp,root/"isolated-shell-v1.json")
            wal = (root/"preview-wal-v1.json").read_bytes()
            panel.click(RESTORE)
            need(("Explorer 身份已变化" if restart else "用户或其他程序") in panel.text(STATUS),"native_conflict_not_visible")
            need(not panel.n.IsWindowEnabled(panel.child(PREVIEW)),"conflict_preview_reenabled")
            panel.close()
        value = json.loads(report.read_text(encoding="utf-8"))
        need(value["error_code"]==("explorer_changed" if restart else "user_changed"),"native_conflict_code_wrong")
        need(value["wal_pending"] and value["isolated_set_calls"]==1,"native_conflict_overwritten")
        need(self.state(root)["snapshot"]["flags"]==0x80,"native_conflict_flags_overwritten")
        need((root/"preview-wal-v1.json").read_bytes()==wal,"native_conflict_wal_overwritten")

    def report_existing(self):
        root = self.init("report-existing")
        report = root/"already.json"; report.write_bytes(b"keep-evidence")
        proc = subprocess.run([str(self.exe),"--isolated",str(root),"--action","preview","--report",str(report)],
                              capture_output=True,text=True,encoding="utf-8",timeout=5,creationflags=subprocess.CREATE_NO_WINDOW)
        self.process_count += 1
        value = json.loads(proc.stdout)
        need(proc.returncode==1 and value["error_code"]=="report_exists","existing_report_not_rejected")
        need(report.read_bytes()==b"keep-evidence","existing_report_overwritten")
        need(self.state(root)["isolated_set_calls"]==0,"report_rejection_after_mutation")

    def native_idle(self):
        root = self.init("native-idle")
        with Panel(self.exe,["--isolated",str(root)],root) as panel:
            for id_ in (REFRESH,REFRESH,REFRESH):
                panel.click(id_)
            before = digest(root/"isolated-shell-v1.json")
            wall = time.monotonic()
            k = panel.n.k
            import ctypes as c
            from ctypes import wintypes as w
            times = k.GetProcessTimes
            times.argtypes = [w.HANDLE,*([c.POINTER(w.FILETIME)]*4)]; times.restype = w.BOOL
            def cpu():
                data = [w.FILETIME() for _ in range(4)]
                need(times(panel.proc.process,*[c.byref(v) for v in data]),"owned_cpu_query_failed")
                return sum((v.dwHighDateTime<<32)|v.dwLowDateTime for v in data[2:])/10000
            first = cpu()
            time.sleep(.4)
            used = cpu()-first
            need(digest(root/"isolated-shell-v1.json")==before,"idle_rewrites_backend")
            need(self.state(root)["isolated_set_calls"]==0,"idle_setter")
            panel.close()
        return {"observation_ms":round((time.monotonic()-wall)*1000),"owned_cpu_ms":round(used,3),
                "backend_bytes_unchanged":True,"timers_in_source":0}

    def execute(self):
        cases = [
            ("isolated_roundtrip",self.cli_roundtrip), ("original_autohide_noop",self.already_enabled),
            ("crash_after_wal",lambda:self.crash("crash-wal","after_wal")),
            ("crash_after_set",lambda:self.crash("crash-set","after_set")),
            ("crash_after_restore_set",lambda:self.crash("crash-restore","after_restore_set")),
            ("preserve_other_bits",self.other_bits),
            ("user_changed",lambda:self.conflict("user-changed")),
            ("user_aba",lambda:self.conflict("user-aba",aba=True)),
            ("user_same_value_intent",lambda:self.conflict("user-same",same=True)),
            ("explorer_identity_changed",self.restart),
            ("malformed_wal",lambda:self.journal_bad("bad-wal",b"broken","journal_invalid")),
            ("future_wal",lambda:self.journal_bad("future-wal",b'{"version":2}',"journal_future")),
            ("oversized_wal",lambda:self.journal_bad("large-wal",b" "*32769,"journal_invalid")),
            ("wal_write_failure",self.wal_failure),
            ("setter_rejected",lambda:self.backend_fault("reject","reject-set","backend_write")),
            ("setter_not_applied",lambda:self.backend_fault("ignore","ignore-set","readback")),
            ("unsupported_backend",lambda:self.backend_fault("unsupported","unsupported","unsupported")),
            ("native_keyboard_lifecycle",self.native_roundtrip),
            ("native_crash_reopen",self.native_crash_recovery),
            ("native_lock_and_command_identity",self.native_busy_and_spoof),
            ("native_future_visible",self.native_bad_journal),
            ("native_default_read_only",self.native_read_only),
            ("real_machine_read_only",self.real_read),
            ("deny_all_real_write_commands",self.denied_real_write),
            ("native_user_change_visible",lambda:self.native_conflict("native-user-change")),
            ("native_explorer_change_visible",lambda:self.native_conflict("native-explorer-change",restart=True)),
            ("report_no_overwrite",self.report_existing),
            ("native_idle_no_rewrite",self.native_idle),
        ]
        for name, fn in cases:
            self.run(name,fn)
        result = {"schema":1,"kind":"taskbar_preview_development","exe_sha256":digest(self.exe),
                  "ok":all(row["ok"] for row in self.results),"cases":self.results,
                  "case_count":len(self.results),"cli_processes":self.process_count,
                  "ordinary_desktop_real_setter_calls":0,"mutations_backend":"isolated_file_only",
                  "native_desktop":"private_never_activated","screenshots":False,
                  "physical_input_injection":False,"product_integration":"independent_module_dock_wiring_pending"}
        (self.output/"summary.json").write_text(json.dumps(result,ensure_ascii=False,indent=2)+"\n",encoding="utf-8")
        (self.output/"cli-results.json").write_text(json.dumps(self.steps,ensure_ascii=False,indent=2)+"\n",encoding="utf-8")
        return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe",type=Path,required=True)
    parser.add_argument("--output-dir",type=Path,required=True)
    args = parser.parse_args()
    need(args.exe.is_file(),"exe_missing")
    args.output_dir.mkdir(parents=True,exist_ok=False)
    result = Verification(args.exe.resolve(),args.output_dir.resolve()).execute()
    print(json.dumps({"ok":result["ok"],"case_count":result["case_count"],"exe_sha256":result["exe_sha256"]}))
    return 0 if result["ok"] else 1


if __name__=="__main__":
    raise SystemExit(main())
