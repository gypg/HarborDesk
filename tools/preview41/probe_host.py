"""Bounded reproduction of CMD percent-path handling in the two selected hosts."""
import argparse
import base64
import json
from pathlib import Path
import shutil
from config import Q, need, write_json
from owned_controls import Run, session_ok


def main(out):
    need(out.is_relative_to(Q / 'd41') and not out.exists(), 'fresh owned output required')
    root = out / '中[]&E'
    root.mkdir(parents=True)
    ps = "$ProgressPreference='SilentlyContinue';[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false);@{root=[Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($env:HARBOR_PROBE_DIRECTORY));qa=[Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($env:HARBOR_TRIAL_QA_DIRECTORY))}|ConvertTo-Json -Compress"
    encoded = base64.b64encode(ps.encode('utf-16le')).decode('ascii')
    result = dict(passed=False, hosts=[])
    for number, host_name in enumerate(('powershell.exe', 'pwsh.exe')):
        host = Path(shutil.which(host_name))
        native = {}
        row = dict(host=str(host), native=native, probes=[])
        result['hosts'].append(row)
        for mode in ('command', 'encoded'):
            arguments = '-Command "' + ps + '"' if mode == 'command' else '-EncodedCommand ' + encoded
            (root / (mode + '.cmd')).write_bytes(('@echo off\r\nsetlocal DisableDelayedExpansion\r\nset "HARBOR_PROBE_DIRECTORY=%~dp0"\r\n"' + str(host) + '" -NoLogo -NoProfile -NonInteractive ' + arguments + '\r\nexit /b %errorlevel%\r\n').encode('ascii'))
        with Run(out / ('n' + str(number)), out / ('p' + str(number)), native) as run:
            run.env['HARBOR_TRIAL_QA_DIRECTORY'] = str(root)
            for mode in ('command', 'encoded'):
                rec, streams = run.capture(host, ['-NoLogo', '-NoProfile', '-NonInteractive', '-Command',
                    'Set-Location -LiteralPath $env:HARBOR_TRIAL_QA_DIRECTORY; & $env:ComSpec /d /c ' + mode + '.cmd; exit $LASTEXITCODE'], 35)
                actual = {k: base64.b64decode(v).decode('utf-16le') for k, v in json.loads(streams[0]).items()}
                row['probes'].append(dict(mode=mode, actual=actual, matches=actual['root'].rstrip('\\') == str(root), stderr=streams[1]))
            (root / 'invoke.ps1').write_bytes(b"Write-Output 'PASS actual path invocation'\r\n")
            invocation = "$ProgressPreference='SilentlyContinue';$path=Join-Path $env:HARBOR_TRIAL_QA_DIRECTORY 'invoke.ps1';$invoke=if($PSVersionTable.PSVersion.Major -ge 7){$path}else{[Management.Automation.WildcardPattern]::Escape($path)};& $invoke"
            rec, streams = run.capture(host, ['-NoLogo', '-NoProfile', '-NonInteractive', '-EncodedCommand', base64.b64encode(invocation.encode('utf-16le')).decode('ascii')], 35)
            need(streams == ['PASS actual path invocation\n', ''] or streams == ['PASS actual path invocation\r\n', ''], 'actual host path invocation failed')
            row['actual_script_invocation'] = True
            run.finish()
        need(session_ok(native), 'probe cleanup failed')
    result['passed'] = True
    write_json(out / 'receipt.json', result)
    print(json.dumps(result, ensure_ascii=False), flush=True)


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('new_output', type=Path)
    main(p.parse_args().new_output.resolve())
