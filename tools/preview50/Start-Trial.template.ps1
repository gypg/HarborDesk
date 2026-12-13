#requires -Version 5.1
[CmdletBinding()]
param([string]$TrialDirectory=$PSScriptRoot,
      [ValidateSet('49','50')][string]$Version='50',
      [switch]$VersionOnly,[switch]$Clock,[switch]$ClockCheck,
      [switch]$Calendar,[switch]$CalendarCheck,[switch]$Capture,[switch]$CaptureCheck,
      [switch]$Countdown,[switch]$CountdownCheck,[switch]$Organizer,[switch]$OrganizerCheck,
      [switch]$Taskbar,[switch]$TaskbarCheck,[switch]$Performance,[switch]$PerformanceCheck,
      [switch]$WidgetStyleCheck,[switch]$Settings,[switch]$SettingsCheck,
      [switch]$Account,[switch]$AccountCheck,[switch]$Updates,[switch]$UpdatesCheck,[switch]$HelperCheck,
      [switch]$Music,[switch]$MusicOnline,[switch]$MusicCheck,[string]$CollectionsDirectory,[string]$VisualConfig)
$ErrorActionPreference='Stop'
[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
$root=(Get-Item -LiteralPath $TrialDirectory -Force).FullName
$exe=Join-Path $root "$Version/HarborDock.exe"
$hash=@{'49'='@OLD_SHA@';'50'='@NEW_SHA@'}[$Version]
$identity=@{'49'='@BASE_VERSION@';'50'='@VERSION_TEXT@'}[$Version]
$modes=@($VersionOnly,$Clock,$ClockCheck,$Calendar,$CalendarCheck,$Capture,$CaptureCheck,
         $Countdown,$CountdownCheck,$Organizer,$OrganizerCheck,$Taskbar,$TaskbarCheck,
         $Performance,$PerformanceCheck,$WidgetStyleCheck,$Settings,$SettingsCheck,$Account,$AccountCheck,$Updates,$UpdatesCheck,$HelperCheck,$Music,$MusicOnline,$MusicCheck)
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
foreach($key in $dirs.Keys){
    $value=Join-Path $root ('profile/'+$dirs[$key])
    if(($Clock -or $ClockCheck) -and $Version -eq '49'){$value='\\?\'+$value}
    $info.EnvironmentVariables[$key]=$value
}
$homeRoot=Join-Path $root 'profile/home'
$info.EnvironmentVariables['HOMEDRIVE']=[IO.Path]::GetPathRoot($homeRoot).TrimEnd('\')
$info.EnvironmentVariables['HOMEPATH']=$homeRoot.Substring(2)
foreach($key in @($info.EnvironmentVariables.Keys)){
    if($key -match '^(HARBORDOCK_|HARBORDESK_|HARBOR_)'){$info.EnvironmentVariables.Remove($key)}
}
# Hold both generations and each same-directory installer throughout execution.
$held=[Collections.Generic.List[IDisposable]]::new()
$executables=@{'49/HarborDock.exe'='@OLD_SHA@';'50/HarborDock.exe'='@NEW_SHA@';'50/harbor-update-installer.exe'='@INSTALLER_SHA@';'49/harbor-update-installer.exe'='@OLD_INSTALLER_SHA@'}
try{
    foreach($name in $executables.Keys){
        $path=Join-Path $root $name
        for($node=$path;$node;$node=[IO.Path]::GetDirectoryName($node)){
            if([IO.File]::GetAttributes($node) -band [IO.FileAttributes]::ReparsePoint){throw 'unexpected_link_in_trial'}
        }
        $handle=[IO.File]::Open($path,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
        $held.Add($handle)
        $hasher=[Security.Cryptography.SHA256]::Create()
        try{$observedHash=[BitConverter]::ToString($hasher.ComputeHash($handle)).Replace('-','')}finally{$hasher.Dispose()}
        if($executables[$name] -ine $observedHash){
            if($name.EndsWith('installer.exe')){throw 'unexpected_trial_installer'}
            throw 'unexpected_trial_executable'
        }
    }
$auxiliary=@{@AUXILIARY_BINDINGS@}
    foreach($name in $auxiliary.Keys){
        $path=Join-Path $root $name
        for($node=$path;$node;$node=[IO.Path]::GetDirectoryName($node)){
            if([IO.File]::GetAttributes($node) -band [IO.FileAttributes]::ReparsePoint){throw 'unexpected_link_in_trial'}
        }
        $handle=[IO.File]::Open($path,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
        $held.Add($handle);$hasher=[Security.Cryptography.SHA256]::Create()
        try{$observedHash=[BitConverter]::ToString($hasher.ComputeHash($handle)).Replace('-','')}finally{$hasher.Dispose()}
        if($auxiliary[$name] -ine $observedHash){throw 'unexpected_trial_auxiliary'}
    }
    $sums=[IO.File]::ReadAllLines((Join-Path $root 'SHA256SUMS'))
    $seen=[Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach($line in $sums){
        if($line -cnotmatch '^([a-f0-9]{64})  ([^:]+)$'){throw 'invalid_hash_table'}
        $expectedHash=$Matches[1];$member=$Matches[2]
        if(!$seen.Add($member) -or $member.Contains('\') -or $member.StartsWith('/') -or @($member.Split('/') | Where-Object {$_ -in @('..','.','')}).Count){throw 'invalid_hash_member'}
        $path=Join-Path $root $member
        for($node=$path;$node;$node=[IO.Path]::GetDirectoryName($node)){
            if([IO.File]::GetAttributes($node) -band [IO.FileAttributes]::ReparsePoint){throw 'unexpected_link_in_trial'}
        }
        $hasher=[Security.Cryptography.SHA256]::Create()
        $stream=[IO.File]::OpenRead($path)
        try{$actualHash=[BitConverter]::ToString($hasher.ComputeHash($stream)).Replace('-','')}finally{$stream.Dispose();$hasher.Dispose()}
        if($actualHash -ine $expectedHash){throw ('trial_member_hash_mismatch: '+$member)}
    }
    if($seen.Count -ne @HASH_ROWS@){throw 'invalid_hash_member_count'}
$file=[IO.File]::Open($exe,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
try{
    $digest=[Security.Cryptography.SHA256]::Create()
    try{$actual=[BitConverter]::ToString($digest.ComputeHash($file)).Replace('-','')}finally{$digest.Dispose()}
    if($hash -ine $actual){throw 'unexpected_trial_executable'}

    $info.FileName=$exe
    $info.WorkingDirectory=Join-Path $root 'profile/temp'
    $check=$VersionOnly -or $ClockCheck -or $CalendarCheck -or $CaptureCheck -or $CountdownCheck -or $OrganizerCheck -or $TaskbarCheck -or $PerformanceCheck -or $WidgetStyleCheck -or $SettingsCheck -or $AccountCheck -or $UpdatesCheck -or $HelperCheck -or $MusicCheck
    if($check){
        $accountOutput=Join-Path $root ('profile/temp/account-'+[guid]::NewGuid().ToString('N'))
        $info.Arguments=if($ClockCheck){'--clock-check'}elseif($CalendarCheck){'--calendar-check'}elseif($CaptureCheck){'--capture-check'}elseif($CountdownCheck){'--countdown-days-check'}elseif($OrganizerCheck){'--icon-collections-check "'+(Join-Path $root ('profile/temp/o-'+[guid]::NewGuid().ToString('N').Substring(0,8))) + '"'}elseif($TaskbarCheck){'--taskbar-check'}elseif($PerformanceCheck){'--performance-check'}elseif($WidgetStyleCheck){'--widget-style-check'}elseif($SettingsCheck){'--settings-check'}elseif($AccountCheck){'--account-check "'+$accountOutput+'"'}elseif($UpdatesCheck){'--updates-check'}elseif($HelperCheck){'--help'}else{'--version'}
        $expected=if($ClockCheck){'@CLOCK_CHECK@'}elseif($CalendarCheck){'@CALENDAR_CHECK@'}elseif($CaptureCheck){'@CAPTURE_CHECK@'}elseif($CountdownCheck){'@COUNTDOWN_CHECK@'}elseif($OrganizerCheck){'@ORGANIZER_CHECK@'}elseif($TaskbarCheck){'@TASKBAR_CHECK@'}elseif($PerformanceCheck){'@PERFORMANCE_CHECK@'}elseif($WidgetStyleCheck){'@WIDGET_STYLE_CHECK@'}elseif($SettingsCheck){'@SETTINGS_CHECK@'}elseif($AccountCheck){'@ACCOUNT_CHECK@'}elseif($UpdatesCheck){'@UPDATES_CHECK@'}elseif($HelperCheck){'harbor-update-installer --apply REQUEST | --recover JOURNAL'}else{$identity}
        $info.CreateNoWindow=$true
        $info.RedirectStandardOutput=$true
        $info.RedirectStandardError=$true
        $info.StandardOutputEncoding=[Text.UTF8Encoding]::new($false)
        $info.StandardErrorEncoding=[Text.UTF8Encoding]::new($false)
    }elseif($MusicOnline){
        $info.Arguments='--music-online --profile "'+(Join-Path $root 'profile/local/HarborDesk/Media47')+'" --config "'+(Join-Path $root 'media-provider.json')+'"'
        if($VisualConfig){
            if($Version -ne '50'){throw 'visual_config_requires_current50'}
            $chosen=(Get-Item -LiteralPath $VisualConfig -Force).FullName
            if($chosen.Contains('"')){throw 'invalid_visual_config_path'}
            $info.Arguments+=' --visual-config "'+$chosen+'"'
        }
    }elseif($Music){$info.Arguments='--music'}elseif($Updates){$info.Arguments='--updates'}elseif($Clock){$info.Arguments='--clock'}elseif($Calendar){$info.Arguments='--calendar'}elseif($Capture){$info.Arguments='--capture'}elseif($Countdown){$info.Arguments='--countdown-days'}elseif($Taskbar){$info.Arguments='--taskbar'}elseif($Performance){$info.Arguments='--performance'}elseif($Settings){$info.Arguments='--settings'}elseif($Account){$info.Arguments='--account'}elseif($Organizer){
        $info.Arguments='--icon-collections'
        if($CollectionsDirectory){
            $chosen=(Get-Item -LiteralPath $CollectionsDirectory -Force).FullName.TrimEnd('\')
            if($chosen.Contains('"')){throw 'invalid_collections_directory'}
            $info.Arguments+=' "'+$chosen+'"'
        }
    }else{$info.Arguments='--windowed'}
    if($MusicCheck){$info.Arguments='--music-check';$expected='@MUSIC_CHECK@'}
    if($HelperCheck){$info.FileName=Join-Path $root ($Version+'/harbor-update-installer.exe')}
    $process=[Diagnostics.Process]::Start($info)
    try{
        if($check){
            $stdout=$process.StandardOutput.ReadToEndAsync()
            $stderr=$process.StandardError.ReadToEndAsync()
            if(!$process.WaitForExit($(if($WidgetStyleCheck){540000}elseif($OrganizerCheck){90000}elseif($ClockCheck){300000}elseif($SettingsCheck){180000}elseif($AccountCheck){60000}else{30000}))){
                $process.Kill();[void]$process.WaitForExit(5000);throw 'check_timeout'
            }
            $rawOutput=$stdout.GetAwaiter().GetResult()
            $rawErrors=$stderr.GetAwaiter().GetResult()
            $rawPrefix=Join-Path $root ('profile/temp/check-'+[guid]::NewGuid().ToString('N'))
            [IO.File]::WriteAllText($rawPrefix+'.stdout.log',$rawOutput,[Text.UTF8Encoding]::new($false))
            [IO.File]::WriteAllText($rawPrefix+'.stderr.log',$rawErrors,[Text.UTF8Encoding]::new($false))
            [IO.File]::WriteAllText($rawPrefix+'.process.json',(@{image=$info.FileName;arguments=$info.Arguments;pid=$process.Id;exit_code=$process.ExitCode;natural_exit=$true}|ConvertTo-Json -Depth 4),[Text.UTF8Encoding]::new($false))
            $observed=$rawOutput.Replace("`r`n","`n").Trim()
            $errors=$rawErrors.Trim()
            $expected=$expected.Replace("`r`n","`n").Trim()
            if($HelperCheck){
                if($process.ExitCode -ne 1 -or $observed -or $errors -cne $expected){throw 'installer_usage_check_mismatch'}
                $observed='PASS pinned harbor-update-installer usage and natural exit 1'
                $expected=$observed
            }elseif($process.ExitCode -ne 0 -or $errors){throw ('trial_check_failed: '+$errors)}
            if($MusicCheck){
                $musicLines=@($observed -split "`n")
                if($musicLines.Count -ne 3 -or $musicLines[0] -cne 'music-panel .23 native: backend position_ms, LRC cache, pause/resume, keyboard, missing/bad LRC, 64-row scroll anchor, source change, read-only files and close PASS' -or $musicLines[2] -cne $expected){throw 'music_native_output_mismatch'}
                if($musicLines[1] -cnotmatch '^synthetic PCM position_ms: ready=(\d+), playing=(\d+), paused=(\d+), held=(\d+), resumed=(\d+), stopped=(\d+), closed=None$'){throw 'music_position_protocol_mismatch'}
                $ready=[long]$Matches[1];$playing=[long]$Matches[2];$paused=[long]$Matches[3];$heldPosition=[long]$Matches[4];$resumed=[long]$Matches[5];$stopped=[long]$Matches[6]
                if($playing -lt ($ready+50) -or [Math]::Abs($heldPosition-$paused) -gt 80 -or $resumed -le $heldPosition -or $stopped -gt 100){throw 'music_position_assertion_failed'}
                $observed=$expected
            }
            if($SettingsCheck){
                $lines=@($observed -split "`n")
                if($lines.Count -ne 15 -or $lines[-1] -cne '@SETTINGS_PRODUCT@'){throw 'settings_native_output_mismatch'}
                $rows=@($lines[0..13] | ForEach-Object {ConvertFrom-Json -InputObject $_})
                $cases=@($rows | Where-Object {$_.PSObject.Properties.Name -contains 'native_case'})
                $life=@($rows | Where-Object {$_.PSObject.Properties.Name -notcontains 'native_case'})
                $wanted=@('@SETTINGS_CASES@')
                if($cases.Count -ne 13 -or @($cases | Where-Object {$_.status -cne 'PASS'}).Count -or
                   @((Compare-Object -ReferenceObject ($wanted | Sort-Object) -DifferenceObject ($cases.native_case | Sort-Object))).Count){throw 'settings_native_cases_mismatch'}
                if($life.Count -ne 1 -or !$life[0].private_desktop_closed -or !$life[0].original_thread_desktop_restored -or
                   !$life[0].foreground_unchanged -or !$life[0].temporary_profile_removed -or $life[0].real_run_written -ne $false){throw 'settings_native_lifecycle_mismatch'}
                $cleanup=@($cases | Where-Object {$_.native_case -ceq 'qa_key_cleanup'})
                if($cleanup.Count -ne 1 -or !$cleanup[0].temporary_hkcu -or !$cleanup[0].neighbor_preserved -or
                   $cleanup[0].real_run_written -ne $false -or !$cleanup[0].key.StartsWith('Software\HarborDesk.Settings43QA-')){throw 'settings_native_hkcu_mismatch'}
                $observed=$expected
            }
            if($AccountCheck){
                $report=ConvertFrom-Json -InputObject ([IO.File]::ReadAllText((Join-Path $accountOutput 'check.json')))
                if(!$report.passed -or $report.snapshot.window_visible -ne $false -or !$report.snapshot.real_hwnd -or
                   $report.snapshot.snapshot.status -cne 'signed-out' -or !$report.lifecycle.passed -or
                   !$report.lifecycle.workers_stopped -or !$report.lifecycle.userdata_cleared -or !$report.lifecycle.window_destroyed -or
                   $report.lifecycle.default_borrow_failures -ne 0 -or $report.lifecycle.message_loop_exit -ne 0){throw 'account_native_report_mismatch'}
                foreach($event in @('WM_CLOSE','WM_DESTROY','WM_NCDESTROY','WM_NCDESTROY:DefWindowProc')){
                    if($report.lifecycle.events -notcontains $event){throw 'account_native_close_chain_mismatch'}
                }
            }
            if($UpdatesCheck){
                $updateLines=@($observed -split "`n")
                if($updateLines.Count -ne 2 -or $updateLines[1] -cne $expected){throw 'update_native_output_mismatch'}
                $update=ConvertFrom-Json -InputObject $updateLines[0]
                if($update.native_case -cne 'explicit_download_cancel_enter_close_release' -or
                   $update.passed -ne $true -or $update.workers_released -ne 2 -or $update.visible -ne $false){throw 'update_native_lifecycle_mismatch'}
                $observed=$expected
            }
            if($observed -cne $expected){throw 'check_output_mismatch'}
            Write-Output $observed
        }else{$process.WaitForExit()}
        if(!$HelperCheck -and $process.ExitCode -ne 0){throw 'trial_process_failed'}
    }finally{$process.Dispose()}
}finally{$file.Dispose()}
}finally{foreach($item in $held){$item.Dispose()}}
