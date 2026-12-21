"""Dedicated endpoint qualification. Standard library only; never changes routes."""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import time
import uuid

from policy import Failure, Pending, fingerprint, preflight, require, response_matches

PASS_LINE = "PASS synthetic hidden spectrum panel: explicit start, stop/hide/minimize, device loss and close release"
DEVICE_TIMEOUT = 45


def profile_environment(root):
    env = os.environ.copy()
    for key, relative in {"LOCALAPPDATA": "local", "APPDATA": "roaming", "USERPROFILE": "user", "TEMP": "temp", "TMP": "temp"}.items():
        path = root / relative
        path.mkdir(parents=True, exist_ok=True)
        env[key] = str(path)
    return env


def file_snapshot(root):
    return {str(p.relative_to(root)): [p.stat().st_size, p.stat().st_mtime_ns, hashlib.sha256(p.read_bytes()).hexdigest()]
            for p in root.rglob("*") if p.is_file()}


def discovery(audio):
    endpoints, default = audio.endpoints(), audio.default()
    return endpoints, default, dict(
        render_only=True, client_activations=0,
        default_console_fingerprint=fingerprint(default) if default else None,
        endpoints=[dict(endpoint_fingerprint=fingerprint(e.identity), state=e.state, is_default_console=e.identity == default) for e in endpoints],
    )


def synthetic(exe, root):
    from win_panel import Native
    n = Native()
    before = n.GetForegroundWindow()
    environment = profile_environment(root / "profile")
    sentinel = root / "profile" / "sentinel.bin"
    sentinel.write_bytes(b"HarborSpectrumDeviceQA-isolated-synthetic-profile\0")
    files = file_snapshot(root / "profile")
    startup = subprocess.STARTUPINFO()
    startup.dwFlags, startup.wShowWindow = 1, 0
    started = time.monotonic()
    proc = subprocess.Popen([str(exe), "--self-check"], cwd=str(exe.parent), env=environment,
                            startupinfo=startup, creationflags=subprocess.CREATE_NO_WINDOW,
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    owned_foreground = False
    try:
        deadline = started + 15
        while proc.poll() is None:
            foreground = n.GetForegroundWindow()
            owned_foreground |= bool(foreground and n.pid(foreground) == proc.pid)
            if time.monotonic() >= deadline:
                raise Failure("synthetic_cli_timeout")
            time.sleep(.005)
        stdout, stderr = proc.communicate(timeout=1)
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.communicate(timeout=3)
    require(len(stdout) <= 16384 and len(stderr) <= 16384, "synthetic_cli_output_limit")
    text = stdout.decode("utf-8-sig", errors="strict").strip()
    error = stderr.decode("utf-8-sig", errors="strict").strip()
    result = dict(qualification="synthetic_only", exit_code=proc.returncode,
                  elapsed_ms=round((time.monotonic() - started) * 1000),
                  pass_line_matches=text == PASS_LINE, owned_foreground_observed=owned_foreground,
                  foreground_unchanged=n.GetForegroundWindow() == before,
                  profile_unchanged=file_snapshot(root / "profile") == files)
    # Only a known diagnostic is revealed; arbitrary child output can include paths.
    if error:
        result["diagnostic"] = error if error in ("spectrum probe changed foreground window", "could not attach private spectrum desktop") else "child_diagnostic_redacted"
    result["status"] = "pass" if (proc.returncode == 0 and text == PASS_LINE and not owned_foreground and result["foreground_unchanged"] and result["profile_unchanged"]) else "fail"
    return result


def exercise_device(audio, selected, exe, args, root):
    from win_audio import Renderer
    from win_panel import Panel, START, STOP, STATUS, INFO
    endpoints, default, inventory = discovery(audio)
    preflight(endpoints, default, selected, True)
    env = profile_environment(root / "profile")
    sentinel = root / "profile" / "sentinel.bin"
    sentinel.write_bytes(b"HarborSpectrumDeviceQA-isolated-device-profile\0")
    original = file_snapshot(root / "profile")
    samples, checks = [], {}
    panel = Panel(exe, args, env)
    def route():
        require(audio.default() == selected, "default_route_changed_abort_without_reselect")
    with panel:
        route()
        require("尚未启动" in panel.text(STATUS) and not panel.threads(), "panel_did_not_open_idle")
        panel.wait(lambda: max(panel.levels()) <= .02, "idle_graph_not_zero")
        checks["initial_idle"] = True
        # Route is checked at every transition and each 10 ms servicing loop.
        # Activate only the explicitly selected endpoint, never an alternate.
        route()
        with Renderer(audio, selected) as renderer:
            rate = renderer.format["rate"]
            current_tones = ()
            def feed():
                route()
                renderer.feed(current_tones)
            def start():
                route()
                panel.click(START)
                panel.wait(lambda: len(panel.threads()) == 1 and "运行中" in panel.text(STATUS), "capture_not_started", feed=feed)
                info = panel.text(INFO)
                require(f"{rate} Hz" in info and f"{renderer.format['channels']} 声道" in info, "native_sample_format_mismatch")
            def observe(tones, label, seconds=1.2):
                nonlocal current_tones
                current_tones = tones
                end = time.monotonic() + seconds
                next_pixels = 0
                last = None
                while time.monotonic() < end:
                    panel.guard(); feed()
                    require(len(panel.threads()) == 1, "capture_worker_disappeared_or_overlapped")
                    if time.monotonic() >= next_pixels:
                        last = panel.levels()
                        next_pixels = time.monotonic() + .12
                    time.sleep(.01)
                levels = panel.levels() if last is None else last
                targets = response_matches(levels, rate, tones)
                samples.append(dict(stage=label, tones_hz=list(tones), target_bands=targets,
                                    levels=[round(v, 4) for v in levels]))
                (root / "observations.json").write_text(json.dumps(dict(samples=samples, checks=checks), indent=2) + "\n", encoding="utf-8")
            def stopped(label, *, hidden=False):
                panel.wait(lambda: not panel.threads() and "已" in panel.text(STATUS) and "停止" in panel.text(STATUS), "capture_thread_not_released", feed=feed, seconds=2.5)
                require(panel.native.IsWindowEnabled(panel.child(START)), "start_not_reenabled_after_release")
                end = time.monotonic() + .65
                while time.monotonic() < end:
                    panel.guard(); feed()
                    require(not panel.threads(), "capture_thread_reappeared_without_start")
                    if not hidden:
                        require(max(panel.levels()) <= .02, "stopped_graph_still_responding_to_fixture")
                    time.sleep(.02)
                checks[label] = True
                (root / "observations.json").write_text(json.dumps(dict(samples=samples, checks=checks), indent=2) + "\n", encoding="utf-8")
            start()
            observe((375,), "single_low")
            observe((3000,), "single_high")
            observe((375, 3000), "multi_tone")
            panel.click(STOP)
            stopped("stop_released_while_fixture_continues")
            start()
            observe((375,), "explicit_restart")
            panel.hide()
            stopped("hidden_released_while_fixture_continues", hidden=True)
            panel.show()
            stopped("show_did_not_restart")
            start()
            observe((3000,), "restart_after_show")
            checks["explicit_restart_after_show"] = True
            # Close while capture is active; Renderer stays owned until close
            # completes and is then stopped/released in the creating thread.
            panel.close()
            require(not panel.forced_cleanup, "panel_required_forced_owned_job_cleanup")
            require(panel.exit_code == 0, "panel_nonzero_exit_on_active_close")
            checks["active_close_process_reaped"] = True
        require(audio.default() == selected, "default_route_changed_at_end")
    require(file_snapshot(root / "profile") == original, "isolated_profile_was_modified")
    require(panel.native.GetForegroundWindow() == panel.foreground, "input_foreground_changed_at_end")
    return dict(status="pass", qualification="real_dedicated_render_loopback", checks=checks,
                sample_rate=rate, samples=samples, capture_method=panel.capture_method,
                profile_unchanged=True, foreground_unchanged=True,
                endpoint_fingerprint=fingerprint(selected), renderer_released=True)


def parser():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("mode", choices=["enumerate", "preflight", "synthetic", "device"])
    p.add_argument("--report-dir", type=Path, required=True)
    p.add_argument("--panel", type=Path)
    p.add_argument("--panel-arg", action="append", default=[])
    p.add_argument("--endpoint-id")
    p.add_argument("--dedicated-test-endpoint", action="store_true")
    p.add_argument("--reveal-endpoint-ids", action="store_true", help="local enumerate stdout only; reports keep fingerprints")
    p.add_argument("--worker", action="store_true", help=argparse.SUPPRESS)
    return p


def run(options):
    root = options.report_dir.resolve()
    root.mkdir(parents=True, exist_ok=True)
    run_dir = root if options.worker else root / (time.strftime("run-%Y%m%d-%H%M%S-") + uuid.uuid4().hex[:8])
    run_dir.mkdir(parents=True, exist_ok=True)
    report = dict(schema=1, mode=options.mode, recorded_at=time.strftime("%Y-%m-%dT%H:%M:%S%z"),
                  status="pending", device_qualification="pending", fixture_pcm_saved=False,
                  endpoint_route_setters_used=False, microphone_opened=False)
    report["tool_source_sha256"] = {p.name: hashlib.sha256(p.read_bytes()).hexdigest()
                                    for p in sorted(Path(__file__).parent.glob("*.py"))}
    try:
        if options.panel:
            options.panel = options.panel.resolve()
            require(options.panel.is_file(), "panel_executable_missing")
            report["panel_sha256"] = hashlib.sha256(options.panel.read_bytes()).hexdigest()
        if options.mode == "synthetic":
            require(options.panel is not None, "panel_executable_required")
            result = synthetic(options.panel, run_dir)
            report.update(status=result["status"], synthetic=result,
                          device_pending_reason="synthetic_path_does_not_open_real_endpoint")
        elif options.mode == "device" and not options.worker:
            # A bounded supervising process. The worker owns a kill-on-close
            # job for its product child; a stalled native readback cannot orphan
            # product capture. No commands ever target an existing process.
            require(options.panel is not None, "panel_executable_required")
            cmd = [sys.executable, "-B", str(Path(__file__).resolve()), "device", "--worker", "--report-dir", str(run_dir), "--panel", str(options.panel)]
            if options.endpoint_id is not None:
                cmd += ["--endpoint-id", options.endpoint_id]
            if options.dedicated_test_endpoint:
                cmd += ["--dedicated-test-endpoint"]
            for arg in options.panel_arg:
                cmd += ["--panel-arg=" + arg]
            try:
                proc = subprocess.run(cmd, capture_output=True, timeout=DEVICE_TIMEOUT,
                                      creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
            except subprocess.TimeoutExpired:
                raise Failure("device_worker_timeout_owned_job_cleanup")
            result_path = run_dir / "worker-result.json"
            require(result_path.is_file(), "device_worker_result_missing")
            report = json.loads(result_path.read_text(encoding="utf-8"))
            require(proc.returncode in (0, 1, 2), "device_worker_unexpected_exit")
        else:
            from win_audio import Audio
            with Audio() as audio:
                endpoints, default, inventory = discovery(audio)
                report["inventory"] = inventory
                if options.reveal_endpoint_ids:
                    require(options.mode == "enumerate", "endpoint_id_reveal_is_enumerate_only")
                    for endpoint in endpoints:
                        print(json.dumps(dict(endpoint_id=endpoint.identity, state=endpoint.state,
                                              default_console=endpoint.identity == default), ensure_ascii=False))
                if options.mode == "enumerate":
                    report.update(status="pass", device_pending_reason="read_only_enumeration_no_dedicated_selection")
                else:
                    preflight(endpoints, default, options.endpoint_id, options.dedicated_test_endpoint)
                    if options.mode == "preflight":
                        report.update(status="pass", device_pending_reason="preflight_only_no_audio_client_opened")
                    else:
                        require(options.panel is not None, "panel_executable_required")
                        report["device"] = exercise_device(audio, options.endpoint_id, options.panel, options.panel_arg, run_dir)
                        report.update(status="pass", device_qualification="pass")
    except Pending as error:
        report.update(status="pending", reason=str(error))
    except Failure as error:
        report.update(status="fail", reason=str(error))
    except Exception as error:
        report.update(status="fail", reason="unexpected_" + type(error).__name__)
    target = run_dir / ("worker-result.json" if options.worker else "result.json")
    target.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(dict(status=report["status"], mode=options.mode,
                          device_qualification=report.get("device_qualification", "pending"),
                          reason=report.get("reason", report.get("device_pending_reason"))), ensure_ascii=False))
    return {"pass": 0, "fail": 1, "pending": 2}[report["status"]]


if __name__ == "__main__":
    sys.exit(run(parser().parse_args()))
