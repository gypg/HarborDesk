#requires -Version 5.1
[CmdletBinding()]
param([string]$TrialDirectory=$PSScriptRoot,
      [ValidateSet('39','40')][string]$Version='40',
      [switch]$VersionOnly,[switch]$Clock,[switch]$ClockCheck,
      [switch]$Calendar,[switch]$CalendarCheck,[switch]$Capture,[switch]$CaptureCheck,
      [switch]$Countdown,[switch]$CountdownCheck,[switch]$Organizer,[switch]$OrganizerCheck,
      [switch]$Taskbar,[switch]$TaskbarCheck,[string]$CollectionsDirectory)
$ErrorActionPreference='Stop'
[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
$root=(Get-Item -LiteralPath $TrialDirectory -Force).FullName
$exe=Join-Path $root "$Version/HarborDock.exe"
$hash=@{'39'='@OLD_SHA@';'40'='@NEW_SHA@'}[$Version]
$identity=@{'39'='@BASE_VERSION@';'40'='@VERSION_TEXT@'}[$Version]
$modes=@($VersionOnly,$Clock,$ClockCheck,$Calendar,$CalendarCheck,$Capture,$CaptureCheck,
         $Countdown,$CountdownCheck,$Organizer,$OrganizerCheck,$Taskbar,$TaskbarCheck)
if(@($modes | Where-Object { $_.IsPresent }).Count -gt 1){throw 'conflicting_modes'}
if($CollectionsDirectory -and !$Organizer){throw 'collections_directory_requires_organizer'}
$dirs=@{LOCALAPPDATA='local';APPDATA='roaming';PROGRAMDATA='common';TMP='temp';TEMP='temp';USERPROFILE='home';HOME='home'}
$info=[Diagnostics.ProcessStartInfo]::new()
$info.UseShellExecute=$false
foreach($p in @($exe)+@($dirs.Values | ForEach-Object {Join-Path $root "profile/$_"})){
    for($q=$p; $q; $q=[IO.Path]::GetDirectoryName($q)){
        if([IO.File]::GetAttributes($q) -band [IO.FileAttributes]::ReparsePoint){throw 'unexpected_link_in_trial'}
    }
}
foreach($key in $dirs.Keys){$info.EnvironmentVariables[$key]=Join-Path $root ('profile/'+$dirs[$key])}
$homeRoot=$info.EnvironmentVariables['USERPROFILE']
$info.EnvironmentVariables['HOMEDRIVE']=[IO.Path]::GetPathRoot($homeRoot).TrimEnd('\')
$info.EnvironmentVariables['HOMEPATH']=$homeRoot.Substring(2)
foreach($key in @($info.EnvironmentVariables.Keys)){
    if($key -match '^(HARBORDOCK_|HARBORDESK_|HARBOR_)'){$info.EnvironmentVariables.Remove($key)}
}
$file=[IO.File]::Open($exe,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
try{
    $digest=[Security.Cryptography.SHA256]::Create()
    try{$actual=[BitConverter]::ToString($digest.ComputeHash($file)).Replace('-','')}finally{$digest.Dispose()}
    if($hash -ine $actual){throw 'unexpected_trial_executable'}
    $info.FileName=$exe
    $info.WorkingDirectory=Join-Path $root 'profile/temp'
    $check=$VersionOnly -or $ClockCheck -or $CalendarCheck -or $CaptureCheck -or $CountdownCheck -or $OrganizerCheck -or $TaskbarCheck
    if($check){
        $info.Arguments=if($ClockCheck){'--clock-check'}elseif($CalendarCheck){'--calendar-check'}elseif($CaptureCheck){'--capture-check'}elseif($CountdownCheck){'--countdown-days-check'}elseif($OrganizerCheck){'--icon-collections-check "'+(Join-Path $root ('profile/temp/organizer-'+[guid]::NewGuid().ToString('N'))) + '"'}elseif($TaskbarCheck){'--taskbar-check'}else{'--version'}
        $expected=if($ClockCheck){'@CLOCK_CHECK@'}elseif($CalendarCheck){'@CALENDAR_CHECK@'}elseif($CaptureCheck){'@CAPTURE_CHECK@'}elseif($CountdownCheck){'@COUNTDOWN_CHECK@'}elseif($OrganizerCheck){'@ORGANIZER_CHECK@'}elseif($TaskbarCheck){'@TASKBAR_CHECK@'}else{$identity}
        $info.CreateNoWindow=$true
        $info.RedirectStandardOutput=$true
        $info.RedirectStandardError=$true
        $info.StandardOutputEncoding=[Text.UTF8Encoding]::new($false)
        $info.StandardErrorEncoding=[Text.UTF8Encoding]::new($false)
    }elseif($Clock){$info.Arguments='--clock'}elseif($Calendar){$info.Arguments='--calendar'}elseif($Capture){$info.Arguments='--capture'}elseif($Countdown){$info.Arguments='--countdown-days'}elseif($Taskbar){$info.Arguments='--taskbar'}elseif($Organizer){
        $info.Arguments='--icon-collections'
        if($CollectionsDirectory){
            $chosen=(Get-Item -LiteralPath $CollectionsDirectory -Force).FullName.TrimEnd('\')
            if($chosen.Contains('"')){throw 'invalid_collections_directory'}
            $info.Arguments+=' "'+$chosen+'"'
        }
    }else{$info.Arguments='--windowed'}
    $process=[Diagnostics.Process]::Start($info)
    try{
        if($check){
            $stdout=$process.StandardOutput.ReadToEndAsync()
            $stderr=$process.StandardError.ReadToEndAsync()
            if(!$process.WaitForExit($(if($OrganizerCheck){90000}elseif($ClockCheck){120000}else{20000}))){
                $process.Kill();[void]$process.WaitForExit(5000);throw 'check_timeout'
            }
            $observed=$stdout.GetAwaiter().GetResult().Trim()
            $errors=$stderr.GetAwaiter().GetResult().Trim()
            if($process.ExitCode -ne 0 -or $errors){throw ('trial_check_failed: '+$errors)}
            if($observed -cne $expected){throw 'check_output_mismatch'}
            Write-Output $observed
        }else{$process.WaitForExit()}
        if($process.ExitCode -ne 0){throw 'trial_process_failed'}
    }finally{$process.Dispose()}
}finally{$file.Dispose()}
