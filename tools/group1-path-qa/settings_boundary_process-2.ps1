param([Parameter(Mandatory=$true)][string]$Request)
$ErrorActionPreference='Stop'
[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
$r=ConvertFrom-Json -InputObject ([IO.File]::ReadAllText($Request,[Text.Encoding]::UTF8))
$info=[Diagnostics.ProcessStartInfo]::new()
$info.FileName=$r.exe
$info.Arguments='--settings-check'
$info.UseShellExecute=$false
$info.CreateNoWindow=$true
$info.RedirectStandardOutput=$true
$info.RedirectStandardError=$true
$info.StandardOutputEncoding=[Text.UTF8Encoding]::new($false)
$info.StandardErrorEncoding=[Text.UTF8Encoding]::new($false)
$dirs=@{LOCALAPPDATA='local';APPDATA='roaming';PROGRAMDATA='common';TMP='temp';TEMP='temp';USERPROFILE='home';HOME='home'}
foreach($key in $dirs.Keys){$info.EnvironmentVariables[$key]=Join-Path $r.root ('profile/'+$dirs[$key])}
$homeRoot=Join-Path $r.root 'profile/home'
$info.EnvironmentVariables['HOMEDRIVE']=[IO.Path]::GetPathRoot($homeRoot).TrimEnd('\')
$info.EnvironmentVariables['HOMEPATH']=$homeRoot.Substring(2)
foreach($key in @($info.EnvironmentVariables.Keys)){
    if($key -match '^(HARBORDOCK_|HARBORDESK_|HARBOR_)'){$info.EnvironmentVariables.Remove($key)}
}
$info.EnvironmentVariables['HARBOR_G1_PATH_DIAGNOSTIC']=$r.diagnostic
$p=[Diagnostics.Process]::Start($info)
$forced=$false
try{
    $stdout=$p.StandardOutput.ReadToEndAsync()
    $stderr=$p.StandardError.ReadToEndAsync()
    if(!$p.WaitForExit(180000)){$forced=$true;$p.Kill();[void]$p.WaitForExit(5000)}
    [IO.File]::WriteAllText($r.stdout,$stdout.GetAwaiter().GetResult(),[Text.UTF8Encoding]::new($false))
    [IO.File]::WriteAllText($r.stderr,$stderr.GetAwaiter().GetResult(),[Text.UTF8Encoding]::new($false))
    $receipt=[ordered]@{pid=$p.Id;exit_code=$p.ExitCode;natural_exit=(!$forced);forced_cleanup=$forced;settings_wait_ms=180000}
    [IO.File]::WriteAllText($r.receipt,($receipt | ConvertTo-Json -Depth 10),[Text.UTF8Encoding]::new($false))
}finally{$p.Dispose()}
