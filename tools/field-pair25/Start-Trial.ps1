#requires -Version 5.1
[CmdletBinding()]
param([Parameter(Mandatory,Position=0)][string]$TrialDirectory,
      [Parameter(Mandatory,Position=1)][ValidateSet('24','25')][string]$Version,[switch]$VersionOnly)
$ErrorActionPreference = 'Stop'
$root=(Get-Item -LiteralPath $TrialDirectory -Force).FullName
$exe=Join-Path $root "$Version/HarborDock.exe"
$hash=@{'24'='c0e0665e640337b65a168e17ec02b6f7fb43ed617b120f31a31c2468bdb598a1';'25'='f5e777f8c582e6db3236fc5af117a5a0f0c545c53212dbe76dfd6915ce5ea773'}[$Version]
$dirs=@{LOCALAPPDATA='local';APPDATA='roaming';PROGRAMDATA='common';TMP='temp';TEMP='temp';USERPROFILE='home';HOME='home'}
$info=[Diagnostics.ProcessStartInfo]::new(); $info.UseShellExecute=$false
foreach ($p in @($exe) + @($dirs.Values | ForEach-Object { Join-Path $root "profile/$_" })) {
    for ($q=$p; $q; $q=[IO.Path]::GetDirectoryName($q)) {
        if ([IO.File]::GetAttributes($q) -band [IO.FileAttributes]::ReparsePoint) { throw 'unexpected_link_in_trial' }
    }
}
foreach($key in $dirs.Keys) { $info.EnvironmentVariables[$key] = Join-Path $root ('profile/'+$dirs[$key]) }
$homeRoot=$info.EnvironmentVariables['USERPROFILE']
$info.EnvironmentVariables['HOMEDRIVE']=[IO.Path]::GetPathRoot($homeRoot).TrimEnd('\')
$info.EnvironmentVariables['HOMEPATH']=$homeRoot.Substring(2)
foreach($key in @($info.EnvironmentVariables.Keys)) { if($key -match '^(HARBORDOCK_|HARBORDESK_|HARBOR_)') { $info.EnvironmentVariables.Remove($key) } }
$file=[IO.File]::Open($exe,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
try {
    $digest=[Security.Cryptography.SHA256]::Create()
    try { $actual=[BitConverter]::ToString($digest.ComputeHash($file)).Replace('-','') } finally { $digest.Dispose() }
    if ($hash -ine $actual) { throw 'unexpected_trial_executable' }
    $info.FileName=$exe; $info.WorkingDirectory=Join-Path $root 'profile/temp'
    if ($VersionOnly) { $info.Arguments='--version'; $info.CreateNoWindow=$true; $info.RedirectStandardOutput=$true }
    else { $info.Arguments='--windowed' }
    $p=[Diagnostics.Process]::Start($info)
    try {
        if($VersionOnly) {
            $stdout=$p.StandardOutput.ReadToEndAsync()
            if(!$p.WaitForExit(10000)) { $p.Kill(); [void]$p.WaitForExit(5000); throw 'version_timeout' }
            if($stdout.GetAwaiter().GetResult().Trim() -cne "HarborDesk Dock 0.6.0-preview.$Version") {throw 'version_mismatch'}
            Write-Output "HarborDesk Dock 0.6.0-preview.$Version"
        } else { $p.WaitForExit() }
        if($p.ExitCode -ne 0) { throw 'trial_process_failed' }
    } finally { $p.Dispose() }
} finally { $file.Dispose() }
