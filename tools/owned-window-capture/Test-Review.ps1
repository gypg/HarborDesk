#requires -Version 5.1
[CmdletBinding()]
param([Parameter(Mandatory=$true)][string]$ValidTrace,
      [Parameter(Mandatory=$true)][string]$OutputDirectory)
$ErrorActionPreference='Stop'
if(Test-Path -LiteralPath $OutputDirectory) {throw 'new_output_directory_required'}
$out=[IO.Path]::GetFullPath($OutputDirectory);$null=[IO.Directory]::CreateDirectory($out)
$original=[IO.File]::ReadAllLines([IO.Path]::GetFullPath($ValidTrace))
$fixtures=@(
    @{name='valid';change={param($r)};accepted=$true},
    @{name='missing_binding';change={param($r) $r|Where-Object {$_.type -eq 'binding'}|ForEach-Object {$_.process_job_image_creation_class_nonce_verified=$false}}},
    @{name='capture_gate_bypassed';change={param($r) $x=@($r|Where-Object {$_.type -eq 'pre_capture_negative'})[0];$x.capture_item_created=$true}},
    @{name='create_for_window_error';change={param($r) $r|Where-Object {$_.type -eq 'api' -and $_.stage -eq 'IGraphicsCaptureItemInterop.CreateForWindow'}|ForEach-Object {$_.hresult='0x80070057'}}},
    @{name='unissued_token';change={param($r) $x=@($r|Where-Object {$_.type -eq 'frame' -and $_.accepted})[0];$x.decoded_token=999999}},
    @{name='accepted_bad_dimensions';change={param($r) $x=@($r|Where-Object {$_.type -eq 'frame' -and $_.accepted})[0];$x.width=511}},
    @{name='static_region_changed';change={param($r) $x=@($r|Where-Object {$_.type -eq 'frame' -and $_.accepted})[0];$x.static_fnv64='0000000000000000'}},
    @{name='still_content_changed';change={param($r) $x=@($r|Where-Object {$_.type -eq 'frame' -and $_.phase -eq 'still_a' -and $_.accepted})[0];$x.frame_fnv64='0000000000000000'}},
    @{name='time_regressed';change={param($r) $x=@($r|Where-Object {$_.type -eq 'frame'})[1];$x.wgc_time_100ns=0}},
    @{name='pixel_mismatch_outside_resize';change={param($r) $x=@($r|Where-Object {$_.type -eq 'frame' -and $_.phase -eq 'still_a' -and $_.accepted})[0];$x.accepted=$false;$x.reason='dynamic_pixels';$x.resize_transition_context=$false}},
    @{name='geometry_transition_without_evidence';change={param($r) $x=@($r|Where-Object {$_.type -eq 'frame' -and $_.accepted})[0];$x.accepted=$false;$x.reason='geometry_transition'}},
    @{name='nonce_rejection_promoted';change={param($r) $x=@($r|Where-Object {$_.type -eq 'frame' -and $_.reason -eq 'dynamic_nonce'})[0];$x.accepted=$true;$x.reason='accepted'}},
    @{name='size_rejection_without_size_change';change={param($r) $r|Where-Object {$_.type -eq 'frame' -and $_.reason -eq 'dimensions'}|ForEach-Object {$_.width=512;$_.height=160}}},
    @{name='owned_window_activated';change={param($r) $r|Where-Object {$_.type -eq 'cleanup'}|ForEach-Object {$_.owned_window_ever_foreground=$true}}},
    @{name='child_still_active';change={param($r) $r|Where-Object {$_.type -eq 'cleanup'}|ForEach-Object {$_.job_active_processes=1}}},
    @{name='zero_frames_claimed_pass';change={param($r) $r|Where-Object {$_.type -eq 'frame'}|ForEach-Object {$_.type='omitted'}}}
)
$hostExe=(Get-Process -Id $PID).Path;$results=@()
foreach($fixture in $fixtures) {
    $rows=@($original|Where-Object {$_}|ForEach-Object {$_|ConvertFrom-Json})
    & $fixture.change $rows
    $trace=Join-Path $out ($fixture.name+'.jsonl');$report=Join-Path $out ($fixture.name+'-review.json')
    $text=($rows|ForEach-Object {$_|ConvertTo-Json -Compress -Depth 8}) -join "`n"
    [IO.File]::WriteAllText($trace,($text+"`n"),[Text.UTF8Encoding]::new($false))
    $i=New-Object Diagnostics.ProcessStartInfo;$i.FileName=$hostExe
    $i.Arguments='-NoProfile -ExecutionPolicy Bypass -File "'+(Join-Path $PSScriptRoot 'Review.ps1')+'" -Trace "'+$trace+'" -OutputReport "'+$report+'"'
    $i.UseShellExecute=$false;$i.CreateNoWindow=$true;$i.RedirectStandardOutput=$true;$i.RedirectStandardError=$true
    $p=New-Object Diagnostics.Process;$p.StartInfo=$i
    try {
        $null=$p.Start();$stdout=$p.StandardOutput.ReadToEndAsync();$stderr=$p.StandardError.ReadToEndAsync()
        if(-not $p.WaitForExit(15000)) {$p.Kill();$p.WaitForExit();throw 'review_test_timeout'}
        $null=$stdout.GetAwaiter().GetResult();$errorText=$stderr.GetAwaiter().GetResult();$code=$p.ExitCode
    } finally {$p.Dispose()}
    $actual=Get-Content -LiteralPath $report -Raw|ConvertFrom-Json
    $expected=[bool]$fixture.accepted
    if(($expected -and ($code -ne 0 -or $actual.status -ne 'PASS_WINDOW_COMPOSITOR_ONLY')) -or (-not $expected -and ($code -ne 1 -or $actual.status -ne 'REJECTED'))) {throw ('review_test_failed_'+$fixture.name)}
    $results+=@{case=$fixture.name;passed=$true;expected_accept=$expected;status=$actual.status;reason=$actual.reason}
}
$record=@{schema=1;status='PASS';tests=$results.Count;cases=$results;host_version=$PSVersionTable.PSVersion.ToString();physical_scanout=$false;all_mutations_are_offline_replays=$true}
$json=$record|ConvertTo-Json -Depth 8
[IO.File]::WriteAllText((Join-Path $out 'tests.json'),$json,[Text.UTF8Encoding]::new($false));$json
