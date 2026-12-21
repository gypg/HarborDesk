#requires -Version 5.1
[CmdletBinding()]
param([Parameter(Mandatory=$true)][string]$Trace,
      [Parameter(Mandatory=$true)][string]$OutputReport)
$ErrorActionPreference='Stop'
function Review-Trace([string]$Path) {
    $info=Get-Item -LiteralPath $Path
    if($info.Length -gt 1048576) {throw 'trace_size_bound'}
    $rows=@();foreach($line in ([IO.File]::ReadAllLines($info.FullName))) {if($line) {$rows+=($line|ConvertFrom-Json)}}
    function Assert([bool]$ok,[string]$why) {if(-not $ok) {throw $why}}
    Assert ($rows.Count -ge 10 -and $rows.Count -le 600) 'trace_row_bound'
    Assert ($rows[0].type -eq 'header' -and $rows[0].schema -eq 1 -and $rows[0].channel -eq 'WGC_owned_window' -and $rows[0].physical_scanout -eq $false -and $rows[0].images_written -eq 0) 'header'
    $binding=@($rows|Where-Object {$_.type -eq 'binding'})
    Assert ($binding.Count -eq 1 -and $binding[0].process_job_image_creation_class_nonce_verified -eq $true -and $binding[0].run_nonce -cmatch '^[0-9a-f]{16}$') 'owned_binding'
    $scene=@($rows|Where-Object {$_.type -eq 'scene'})
    Assert ($scene.Count -eq 1 -and $scene[0].fixture_style -eq 'noactivate_appwindow' -and $scene[0].on_input_desktop -eq $true -and $scene[0].cloaked -eq 0) 'capture_scene'
    $gate=@($rows|Where-Object {$_.type -eq 'pre_capture_negative'})
    Assert ($gate.Count -eq 3) 'pre_capture_gate_count'
    Assert (@($gate|Where-Object {$_.rejected -ne $true -or $_.capture_item_created -ne $false}).Count -eq 0) 'pre_capture_gate_bypass'
    foreach($api in @('IGraphicsCaptureItemInterop.CreateForWindow','GraphicsCaptureSession.StartCapture','capture_close')) {
        $actual=@($rows|Where-Object {$_.type -eq 'api' -and $_.stage -eq $api})
        Assert ($actual.Count -eq 1 -and $actual[0].hresult -eq '0x00000000') ('api_'+$api)
    }
    $requests=@{};$phases=@{};$hashes=@{};$static=@{};$changing=@{};$reasons=@{};$index=0;$accepted=0;$last=[Int64]-1;$resizePending=$false
    foreach($row in $rows) {
        if($row.type -eq 'request') {
            $key=[string]$row.token
            Assert (-not $requests.ContainsKey($key)) 'duplicate_request_token'
            $requests[$key]=$row
            if($row.phase -eq 'reject_size') {$resizePending=$true}
        }
        if($row.type -ne 'frame') {continue}
        ++$index
        Assert ($row.index -eq $index) 'frame_index'
        Assert ($row.wgc_time_100ns -gt $last) 'frame_clock'
        $last=[Int64]$row.wgc_time_100ns
        if($row.accepted -eq $true) {
            ++$accepted;$key=[string]$row.decoded_token
            Assert ($requests.ContainsKey($key)) 'unissued_token'
            $request=$requests[$key]
            Assert ($row.reason -eq 'accepted' -and $row.phase -eq $request.phase -and $request.fault -eq 0) 'accepted_phase'
            Assert ($row.binding_before_and_after -eq $true) 'lost_binding'
            Assert ($row.width -eq 512 -and $row.height -eq 160) 'accepted_dimensions'
            Assert ($row.client_width_at_receive -eq 512 -and $row.client_height_at_receive -eq 160 -and $row.client_width_after_read -eq 512 -and $row.client_height_after_read -eq 160) 'accepted_client_geometry'
            Assert ($row.receive_qpc -ge $request.qpc) 'request_after_receive'
            Assert ($row.frame_fnv64 -cmatch '^[0-9a-f]{16}$' -and $row.static_fnv64 -cmatch '^[0-9a-f]{16}$') 'missing_same_frame_hashes'
            $static[[string]$row.static_fnv64]=$true
            if(-not $phases.ContainsKey($row.phase)) {$phases[$row.phase]=0;$hashes[$row.phase]=@{}}
            $phases[$row.phase]++;$hashes[$row.phase][[string]$row.frame_fnv64]=$true
            if($row.phase -eq 'changing') {$changing[$key]=$true}
            if($row.phase -eq 'recovered_still') {$resizePending=$false}
        } else {
            Assert ($row.accepted -eq $false) 'frame_accepted_type'
            Assert ($row.reason -in @('dynamic_nonce','dynamic_crc','static_packet','dimensions','geometry_transition','dynamic_pixels')) 'unexpected_rejection'
            if(-not $reasons.ContainsKey($row.reason)) {$reasons[$row.reason]=0};$reasons[$row.reason]++
            if($row.reason -eq 'dimensions') {Assert ($row.width -ne 512 -or $row.height -ne 160) 'size_rejection_without_size_change'}
            if($row.reason -eq 'geometry_transition') {Assert ($row.client_width_at_receive -ne $row.width -or $row.client_height_at_receive -ne $row.height -or $row.client_width_after_read -ne $row.client_width_at_receive -or $row.client_height_after_read -ne $row.client_height_at_receive) 'geometry_rejection_without_transition'}
            if($row.reason -eq 'dynamic_pixels') {Assert ($resizePending -and $row.resize_transition_context -eq $true -and $row.requested_phase -in @('reject_size','recovered_still')) 'unexplained_pixel_mismatch'}
            if($row.reason -eq 'dynamic_nonce') {Assert ($row.decoded_token -eq 300) 'nonce_rejection_token'}
            if($row.reason -eq 'dynamic_crc') {Assert ($row.decoded_token -eq 301) 'crc_rejection_token'}
            if($row.reason -eq 'static_packet') {Assert ($row.decoded_token -eq 302) 'static_rejection_token'}
        }
    }
    Assert ($index -le 500 -and $accepted -gt 0) 'no_accepted_frames'
    foreach($phase in @('still_a','still_b','recovered_still')) {
        Assert ($phases.ContainsKey($phase) -and $phases[$phase] -ge 2 -and $hashes[$phase].Count -eq 1) ('still_phase_'+$phase)
    }
    Assert ($static.Count -eq 1 -and $changing.Count -ge 6) 'same_frame_static_or_changing'
    foreach($reason in @('dynamic_nonce','dynamic_crc','static_packet','dimensions')) {Assert ($reasons.ContainsKey($reason) -and $reasons[$reason] -ge 1) ('missing_live_rejection_'+$reason)}
    $cleanup=@($rows|Where-Object {$_.type -eq 'cleanup'})
    Assert ($cleanup.Count -eq 1 -and $cleanup[0].graceful_child_exit -eq $true -and $cleanup[0].child_exit_code -eq 0 -and $cleanup[0].job_active_processes -eq 0 -and $cleanup[0].owned_window_ever_foreground -eq $false) 'cleanup'
    # Older development traces used destructor-only cleanup. Accept those for
    # comparison; final native traces explicitly reset owned handle wrappers.
    if($cleanup[0].PSObject.Properties.Name -contains 'owned_handle_wrappers_explicitly_reset') {Assert ($cleanup[0].owned_handle_wrappers_explicitly_reset -eq $true -and $cleanup[0].job_exit_accounting_read -eq $true) 'explicit_handle_cleanup'}
    Assert ($rows[-1].type -eq 'result' -and $rows[-1].exit_code -eq 0 -and $rows[-1].frames_received -eq $index -and $rows[-1].status -eq 'PASS_WINDOW_COMPOSITOR_ONLY') 'terminal_result'
    [ordered]@{schema=1;status='PASS_WINDOW_COMPOSITOR_ONLY';frames=$index;accepted=$accepted;rejected=($index-$accepted);phase_accepted=$phases;distinct_changing_tokens=$changing.Count;distinct_static_hashes=$static.Count;rejections=$reasons;foreground_same_as_start=$cleanup[0].foreground_same_as_start;owned_window_ever_foreground=$false;physical_scanout=$false;images_written=0;historical_R2='unresolved_not_replaced'}
}
if(Test-Path -LiteralPath $OutputReport) {throw 'new_output_report_required'}
try {$report=Review-Trace $Trace}
catch {$code=$_.Exception.Message;if($code -cnotmatch '^[A-Za-z0-9_.]+$') {$code='invalid_trace'};$report=[ordered]@{schema=1;status='REJECTED';reason=$code;physical_scanout=$false}}
$json=$report|ConvertTo-Json -Depth 8
[IO.File]::WriteAllText([IO.Path]::GetFullPath($OutputReport),$json,[Text.UTF8Encoding]::new($false))
$json
if($report.status -eq 'REJECTED') {exit 1}
