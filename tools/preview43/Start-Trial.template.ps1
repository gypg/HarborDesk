#requires -Version 5.1
[CmdletBinding()]
param([string]$TrialDirectory=$PSScriptRoot,
      [ValidateSet('42','43')][string]$Version='43',
      [switch]$VersionOnly,[switch]$Performance,[switch]$PerformanceCheck,
      [switch]$Clock,[switch]$ClockCheck,[switch]$Calendar,[switch]$CalendarCheck,
      [switch]$Capture,[switch]$CaptureCheck,[switch]$Countdown,[switch]$CountdownCheck,
      [switch]$Organizer,[switch]$OrganizerCheck,[switch]$Taskbar,[switch]$TaskbarCheck,
      [switch]$Settings,[switch]$SettingsCheck,[switch]$WidgetStyleCheck,
      [string]$CollectionsDirectory)
$ErrorActionPreference='Stop'
[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
$root=(Get-Item -LiteralPath $TrialDirectory -Force).FullName
$exe=Join-Path $root "$Version/HarborDock.exe"
$hash=@{'42'='@OLD_SHA@';'43'='@NEW_SHA@'}[$Version]
$identity=@{'42'='@BASE_VERSION@';'43'='@VERSION_TEXT@'}[$Version]
$modes=@($VersionOnly,$Performance,$PerformanceCheck,$Clock,$ClockCheck,$Calendar,$CalendarCheck,
         $Capture,$CaptureCheck,$Countdown,$CountdownCheck,$Organizer,$OrganizerCheck,$Taskbar,$TaskbarCheck,$Settings,$SettingsCheck,$WidgetStyleCheck)
if(@($modes | Where-Object {$_.IsPresent}).Count -gt 1){throw 'conflicting_modes'}
if($CollectionsDirectory -and !$Organizer){throw 'collections_directory_requires_organizer'}
$dirs=@{LOCALAPPDATA='local';APPDATA='roaming';PROGRAMDATA='common';TEMP='temp';TMP='temp';USERPROFILE='home';HOME='home'}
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
    if($key -match '^(HARBOR|RUST_LOG)'){$info.EnvironmentVariables.Remove($key)}
}
$file=[IO.File]::Open($exe,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
try{
    $digest=[Security.Cryptography.SHA256]::Create()
    try{$actual=[BitConverter]::ToString($digest.ComputeHash($file)).Replace('-','')}finally{$digest.Dispose()}
    if($hash -ine $actual){throw 'unexpected_trial_executable'}
    $info.FileName=$exe
    $info.WorkingDirectory=Join-Path $root 'profile/temp'
    $check=$VersionOnly -or $PerformanceCheck -or $ClockCheck -or $CalendarCheck -or $CaptureCheck -or $CountdownCheck -or $OrganizerCheck -or $TaskbarCheck -or $SettingsCheck -or $WidgetStyleCheck
    if($check){
        $info.Arguments=if($SettingsCheck){'--settings-check'}elseif($WidgetStyleCheck){'--widget-style-check'}elseif($PerformanceCheck){'--performance-check'}elseif($ClockCheck){'--clock-check'}elseif($CalendarCheck){'--calendar-check'}elseif($CaptureCheck){'--capture-check'}elseif($CountdownCheck){'--countdown-days-check'}elseif($OrganizerCheck){'--icon-collections-check "'+(Join-Path $root ('profile/temp/o'+[guid]::NewGuid().ToString('N'))) + '"'}elseif($TaskbarCheck){'--taskbar-check'}else{'--version'}
        $expected=if($SettingsCheck){if($Version -eq '43'){'@SETTINGS_CHECK@'}else{'@OLD_SETTINGS_CHECK@'}}elseif($WidgetStyleCheck){'@WIDGETSTYLE_CHECK@'}elseif($PerformanceCheck){'@PERFORMANCE_CHECK@'}elseif($ClockCheck){'@CLOCK_CHECK@'}elseif($CalendarCheck){'@CALENDAR_CHECK@'}elseif($CaptureCheck){'@CAPTURE_CHECK@'}elseif($CountdownCheck){'@COUNTDOWN_CHECK@'}elseif($OrganizerCheck){'@ORGANIZER_CHECK@'}elseif($TaskbarCheck){'@TASKBAR_CHECK@'}else{$identity}
        $info.CreateNoWindow=$true
        $info.RedirectStandardOutput=$true
        $info.RedirectStandardError=$true
        $info.StandardOutputEncoding=[Text.UTF8Encoding]::new($false)
        $info.StandardErrorEncoding=[Text.UTF8Encoding]::new($false)
    }elseif($Settings){$info.Arguments='--settings'}elseif($Performance){$info.Arguments='--performance'}elseif($Clock){$info.Arguments='--clock'}elseif($Calendar){$info.Arguments='--calendar'}elseif($Capture){$info.Arguments='--capture'}elseif($Countdown){$info.Arguments='--countdown-days'}elseif($Taskbar){$info.Arguments='--taskbar'}elseif($Organizer){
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
            if(!$process.WaitForExit($(if($WidgetStyleCheck){540000}else{300000}))){
                $process.Kill();[void]$process.WaitForExit(5000);throw 'check_timeout'
            }
            if(!$stdout.Wait(5000) -or !$stderr.Wait(5000)){throw 'check_output_timeout'}
            $observed=$stdout.GetAwaiter().GetResult().Replace("`r`n","`n").Trim()
            $errors=$stderr.GetAwaiter().GetResult().Trim()
            if($process.ExitCode -ne 0 -or $errors){throw ('trial_check_failed: '+$errors)}
            $expected=$expected.Replace("`r`n","`n").Trim()
            if($SettingsCheck -and $Version -eq '43'){
                $lines=@($observed -split "`n")
                if($lines.Count -ne 15 -or $lines[-1] -cne $expected){throw 'settings_check_output_shape'}
                $cases=@($lines[0..12] | ForEach-Object {$_ | ConvertFrom-Json})
                $names=@('controls_hidden_tab_order','edit_focus_cancel_reload_zero_write','explicit_save_all_fields_and_qa_startup','english_dark_scale_actual_consumer','traditional_simplified_and_light_actual_consumer','five_scales_and_native_scroll_reachability','invalid_draft_save_failure_reverts_ui','qa_disable_and_neighbor_preservation','external_file_guard_and_reload_recovery','foreign_startup_preserved_and_failure_visible','original_settings_consume_shared_language_theme_scale','escape_cancel_fonts_brush_released','qa_key_cleanup')
                if(@($cases | Where-Object {$_.status -cne 'PASS'}).Count -or @($cases.native_case | Sort-Object -Unique).Count -ne 13 -or @(Compare-Object $names $cases.native_case).Count){throw 'settings_check_cases'}
                $life=$lines[13] | ConvertFrom-Json
                if($life.private_desktop_closed -ne $true -or $life.original_thread_desktop_restored -ne $true -or $life.foreground_unchanged -ne $true -or $life.temporary_profile_removed -ne $true -or $life.real_run_written -ne $false){throw 'settings_check_lifecycle'}
                $cleanup=@($cases | Where-Object {$_.native_case -ceq 'qa_key_cleanup'})[0]
                if($cleanup.temporary_hkcu -ne $true -or $cleanup.neighbor_preserved -ne $true -or $cleanup.real_run_written -ne $false -or $cleanup.key -cnotmatch '^Software\\HarborDesk\.Settings43QA-[0-9a-f]{32}$'){throw 'settings_check_HKCU_guard'}
            }elseif($observed -cne $expected){throw 'check_output_mismatch'}
            Write-Output $observed
        }else{$process.WaitForExit()}
        if($process.ExitCode -ne 0){throw 'trial_process_failed'}
    }finally{$process.Dispose()}
}finally{$file.Dispose()}
