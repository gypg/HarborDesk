"""Build literal invocations of the known field-kit PowerShell commands, including WinPS 5 paths with []."""
from pathlib import Path


def quoted(value):
    return "'" + str(value).replace("'", "''") + "'"


def shell_args(shell, script, *args):
    prefix=[str(shell),'-NoLogo','-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass']
    if Path(shell).name.lower()!='powershell.exe' or not any(x in str(script) for x in '[]`'):
        return [*prefix,'-File',str(script),*map(str,args)]
    # -File itself fails with a wildcard-range error before script entry on PS 5.1.
    # Escape command lookup, not the ordinary string arguments passed to the script.
    command="& ([Management.Automation.WildcardPattern]::Escape("+quoted(script)+")) "
    switches={'-VersionOnly','-ZipPath','-ExpectedSHA256'}
    command+=' '.join(str(a) if a in switches else quoted(a) for a in args)
    return [*prefix,'-Command',"$global:LASTEXITCODE=0;try {"+command+
            "; if (!$?) {exit 1}; exit $LASTEXITCODE } catch { [Console]::Error.WriteLine($_.Exception.Message); exit 1 }"]
