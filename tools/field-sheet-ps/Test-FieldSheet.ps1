#requires -Version 5.1
[CmdletBinding()]
param([Parameter(Mandatory=$true)][string]$Exe25, [Parameter(Mandatory=$true)][string]$Exe24,
      [Parameter(Mandatory=$true)][string]$OutputDirectory)
$ErrorActionPreference='Stop'
Set-StrictMode -Version 2.0
Import-Module (Join-Path $PSScriptRoot 'FieldSheet.psm1') -Force
$module=Get-Module FieldSheet
$qaOut=& $module { param($p) Resolve-FSPath $p } $OutputDirectory
if ([IO.Directory]::Exists($qaOut) -or [IO.File]::Exists($qaOut)) { throw 'QA_OUTPUT_EXISTS' }
[void][IO.Directory]::CreateDirectory($qaOut)
$fixtures=Join-Path $qaOut 'contract-fixtures'; [void][IO.Directory]::CreateDirectory($fixtures)
$reviews=Join-Path $qaOut 'reviews'; [void][IO.Directory]::CreateDirectory($reviews)
$script:Cases=New-Object Collections.ArrayList
$script:Parity=New-Object Collections.ArrayList
$script:StrictJson=New-Object Collections.ArrayList
$blank25=Join-Path $qaOut '25-not-tested.json'; $blank24=Join-Path $qaOut '24-not-tested.json'

function Assert-QA($Value) { if (-not $Value) { throw 'QA_ASSERTION' } }
function Hash-QA([string]$Path) {
    $stream=[IO.File]::OpenRead($Path); $sha=[Security.Cryptography.SHA256]::Create()
    try {return [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-','').ToLowerInvariant()}
    finally {$sha.Dispose();$stream.Dispose()}
}
function Expect-QAFailure([scriptblock]$Body,[string]$Code='') {
    $failed=$false
    try { [void](& $Body) } catch {
        $failed=$true
        if ($Code -and $_.Exception.Message -cne $Code) { throw 'QA_WRONG_ERROR_CODE' }
    }
    if (-not $failed) { throw 'QA_EXPECTED_FAILURE' }
}
function Case-QA([string]$Name,[scriptblock]$Body) {
    try { [void](& $Body); [void]$script:Cases.Add([ordered]@{name=$Name;passed=$true;kind='tool_contract'}) }
    catch {
        $code='QA_UNEXPECTED_RUNTIME'
        if ($_.Exception.Message -cmatch '^(FIELD|QA)_[A-Z_]+$') { $code=$_.Exception.Message }
        [void]$script:Cases.Add([ordered]@{name=$Name;passed=$false;kind='tool_contract';error_code=$code;line=$_.InvocationInfo.ScriptLineNumber;error_type=$_.Exception.GetType().Name})
    }
}
function Read-QASheet([string]$Path) { return ,(& $module {param($p) Read-FSJson $p} $Path) }
function Save-QASheet([string]$Path,$Value) {
    # The QA receipt contains many fixtures; compact serialization keeps it within
    # the same 16 KiB atomic writer bound as the small product field sheets.
    & $module {param($p,$v) Initialize-FSNative; $full=Resolve-FSPath $p;
        [HarborDock.FieldSheetV1.Json]::WriteNew($full,(ConvertTo-Json -InputObject $v -Depth 12 -Compress))} $Path $Value
}
function Fill-QARow($Sheet,[string]$Name,$Overrides) {
    $spec=& $module {param($n) return ,$script:Fields[$n]} $Name
    $values=[ordered]@{}
    foreach ($key in $spec.Keys) {
        switch ($spec[$key]) { 'bool' {$values[$key]=$true}; 'int' {$values[$key]=0}; 'real' {$values[$key]=60.0} }
    }
    foreach ($key in $Overrides.Keys) { $values[$key]=$Overrides[$key] }
    $Sheet['checks'][$Name]=[ordered]@{status='observed_on_hardware';values=$values}
}
function Parity-QA([string]$Name,[scriptblock]$Mutate,[bool]$Accept=$true,[string]$Check='',[string]$Result='') {
    $sheet=Read-QASheet $blank25; [void](& $Mutate $sheet)
    $path=Join-Path $fixtures ($Name+'.json'); Save-QASheet $path $sheet
    $reviewPath=Join-Path $reviews ($Name+'.json')
    $accepted=$true; $review=$null
    try { $review=Test-HarborFieldSheet -Preview 25 -InputSheet $path -OutputReview $reviewPath } catch { $accepted=$false }
    Assert-QA ($accepted -eq $Accept)
    if ($Accept -and $Check) { Assert-QA ($review.by_check[$Check] -ceq $Result) }
    $row=[ordered]@{name=$Name;sheet='contract-fixtures/'+$Name+'.json';preview=25;ps_accepted=$accepted;kind='synthetic_schema_fixture_not_hardware'}
    if ($accepted) { $row.review='reviews/'+$Name+'.json' }
    [void]$script:Parity.Add($row)
}

Case-QA 'fixed_pair_hashes_no_execution' {
    $pair=Test-HarborFieldPair -Exe25 $Exe25 -Exe24 $Exe24
    Assert-QA ($pair.executed -eq $false -and $pair.candidate.preview -eq 25 -and $pair.previous.preview -eq 24)
    Expect-QAFailure { Test-HarborFieldPair -Exe25 $Exe24 -Exe24 $Exe25 } 'FIELD_EXE_MISMATCH'
}
Case-QA 'new_both_candidates_all_six_pending_bound_actual_host' {
    foreach ($v in @('25','24')) {
        $exe=if ($v -ceq '25') {$Exe25} else {$Exe24}; $output=if ($v -ceq '25') {$blank25} else {$blank24}
        $r=New-HarborFieldSheet -Preview $v -ExePath $exe -OutputSheet $output
        foreach ($value in $r.by_check.Values) { Assert-QA ($value -ceq 'not_tested') }
        $sheet=Read-QASheet $output
        Assert-QA ($sheet['target']['actual_exe_sha256'] -ceq $sheet['candidate']['expected_sha256'])
        Assert-QA ($sheet['target']['observed_on'] -ceq (Get-Date -Format 'yyyy-MM-dd'))
    }
}
Case-QA 'never_overwrite_original_or_existing_review' {
    $before=Hash-QA $blank25; $mtime=[IO.File]::GetLastWriteTimeUtc($blank25)
    Expect-QAFailure { New-HarborFieldSheet -Preview 25 -ExePath $Exe25 -OutputSheet $blank25 } 'FIELD_OUTPUT_EXISTS'
    Expect-QAFailure { Set-HarborFieldObservation -Preview 25 -ExePath $Exe25 -InputSheet $blank25 -OutputSheet $blank25 -Check wifi -Status unavailable } 'FIELD_OUTPUT_EXISTS'
    $output=Join-Path $reviews 'blank-review.json'
    [void](Test-HarborFieldSheet -Preview 25 -InputSheet $blank25 -OutputReview $output)
    Expect-QAFailure { Test-HarborFieldSheet -Preview 25 -InputSheet $blank25 -OutputReview $output } 'FIELD_OUTPUT_EXISTS'
    Assert-QA ((Hash-QA $blank25) -ceq $before -and [IO.File]::GetLastWriteTimeUtc($blank25) -eq $mtime)
}
Case-QA 'unavailable_changes_one_row_preserves_other_five' {
    $output=Join-Path $fixtures 'record-unavailable.json'
    $r=Set-HarborFieldObservation -Preview 25 -ExePath $Exe25 -InputSheet $blank25 -OutputSheet $output -Check classic_bluetooth -Status unavailable
    foreach ($key in $r.by_check.Keys) { Assert-QA ($r.by_check[$key] -ceq $(if ($key -ceq 'classic_bluetooth') {'unavailable'} else {'not_tested'})) }
    $sheet=Read-QASheet $output
    foreach ($v in $sheet['checks']['classic_bluetooth']['values'].Values) { Assert-QA ($null -eq $v) }
}
Case-QA 'all_six_separate_snapshots_preserve_prior_rows_and_sources' {
    $sourceSheetPath=$blank25; $done=0
    foreach ($name in @('clean_win11','mixed_dpi_high_refresh','real_sleep','third_party_tray','wifi','classic_bluetooth')) {
        $valueSheet=Read-QASheet $blank25
        $overrides=@{}
        switch ($name) {
            'clean_win11' {$overrides=@{clean_x64_installation=$false}}
            'mixed_dpi_high_refresh' {$overrides=@{physical_displays=$false;first_scale_percent=100;second_scale_percent=150;first_hz=60;second_hz=144}}
            'real_sleep' {$overrides=@{machine_slept_and_woke=$false;countdown_alerts=0;repeated_alerts_after_restart=0}}
            'third_party_tray' {$overrides=@{third_party_item_selected=$false}}
            default {$overrides=@{physical_adapter=$false;refresh_succeeded=$false;system_settings_checked=$false;dock_count=$null;settings_count=$null}}
        }
        Fill-QARow $valueSheet $name $overrides
        $json=ConvertTo-Json -InputObject $valueSheet['checks'][$name]['values'] -Depth 5 -Compress
        $output=Join-Path $fixtures ('six-snapshots-'+$done+'.json')
        $before=Hash-QA $sourceSheetPath; $mtime=[IO.File]::GetLastWriteTimeUtc($sourceSheetPath)
        $r=Set-HarborFieldObservation -Preview 25 -ExePath $Exe25 -InputSheet $sourceSheetPath -OutputSheet $output -Check $name -Status observed_on_hardware -PhysicalObservation -ValuesJson $json
        Assert-QA ((Hash-QA $sourceSheetPath) -ceq $before -and [IO.File]::GetLastWriteTimeUtc($sourceSheetPath) -eq $mtime)
        $done++
        Assert-QA (@($r.by_check.Values | Where-Object {$_ -ceq 'required_conditions_missing'}).Count -eq $done)
        Assert-QA (@($r.by_check.Values | Where-Object {$_ -ceq 'not_tested'}).Count -eq (6-$done))
        $sourceSheetPath=$output
    }
}
Case-QA 'observed_requires_explicit_physical_confirmation_and_values' {
    $out=Join-Path $fixtures 'must-not-exist.json'
    $recordArgs=@{Preview='25';ExePath=$Exe25;InputSheet=$blank25;OutputSheet=$out;Check='third_party_tray';Status='observed_on_hardware';ValuesJson='{"third_party_item_selected":true,"application_menu_opened":true,"escape_restored_focus":false}'}
    Expect-QAFailure { Set-HarborFieldObservation @recordArgs } 'FIELD_PHYSICAL_CONFIRMATION'
    Assert-QA (-not [IO.File]::Exists($out))
    $recordArgs.Remove('ValuesJson');$recordArgs.PhysicalObservation=$true
    Expect-QAFailure { Set-HarborFieldObservation @recordArgs } 'FIELD_VALUES_REQUIRED'
    $recordArgs.Status='simulated'
    Expect-QAFailure { Set-HarborFieldObservation @recordArgs } 'FIELD_STATUS'
}
Case-QA 'explicit_record_uses_actual_host_does_not_default_failure_to_pass' {
    $out=Join-Path $fixtures 'record-one-synthetic-contract.json'
    $r=Set-HarborFieldObservation -Preview 25 -ExePath $Exe25 -InputSheet $blank25 -OutputSheet $out -Check third_party_tray -Status observed_on_hardware -PhysicalObservation -ValuesJson '{"third_party_item_selected":true,"application_menu_opened":true,"escape_restored_focus":false}'
    Assert-QA ($r.by_check.third_party_tray -ceq 'observed_failure')
    foreach ($k in $r.by_check.Keys) { if ($k -cne 'third_party_tray') { Assert-QA ($r.by_check[$k] -ceq 'not_tested') } }
    $s=Read-QASheet $out; $s['target']['build']=$(if ($s['target']['build'] -eq 19044) {19045} else {19044})
    $stale=Join-Path $fixtures 'stale-target.json'; Save-QASheet $stale $s
    Expect-QAFailure { Set-HarborFieldObservation -Preview 25 -ExePath $Exe25 -InputSheet $stale -OutputSheet (Join-Path $fixtures 'stale-must-not-exist.json') -Check wifi -Status unavailable } 'FIELD_TARGET_CHANGED'
}
Case-QA 'radio_empty_success_failure_null_and_missing_conditions' {
    Parity-QA 'wifi-empty-zero' {param($s) Fill-QARow $s wifi @{dock_count=0;settings_count=0}} $true wifi observed_pass_for_review
    Parity-QA 'wifi-mismatch' {param($s) Fill-QARow $s wifi @{dock_count=2;settings_count=0}} $true wifi observed_failure
    Parity-QA 'wifi-failed-null' {param($s) Fill-QARow $s wifi @{refresh_succeeded=$false;dock_count=$null;settings_count=0}} $true wifi observed_failure
    Parity-QA 'wifi-failed-zero-invalid' {param($s) Fill-QARow $s wifi @{refresh_succeeded=$false;dock_count=0;settings_count=0}} $false
    Parity-QA 'wifi-settings-unread-null' {param($s) Fill-QARow $s wifi @{system_settings_checked=$false;dock_count=0;settings_count=$null}} $true wifi required_conditions_missing
    Parity-QA 'wifi-settings-unread-zero-invalid' {param($s) Fill-QARow $s wifi @{system_settings_checked=$false;dock_count=0;settings_count=0}} $false
    Parity-QA 'wifi-no-adapter' {param($s) Fill-QARow $s wifi @{physical_adapter=$false;dock_count=0;settings_count=0}} $true wifi required_conditions_missing
    Parity-QA 'classic-ble-excluded-condition' {param($s) Fill-QARow $s classic_bluetooth @{classic_devices_only=$false;dock_count=0;settings_count=0}} $true classic_bluetooth required_conditions_missing
}
Case-QA 'display_physical_conditions_ranges_and_fractional_refresh' {
    Parity-QA 'display-good' {param($s) Fill-QARow $s mixed_dpi_high_refresh @{first_scale_percent=100;second_scale_percent=150;first_hz=60;second_hz=144}} $true mixed_dpi_high_refresh observed_pass_for_review
    Parity-QA 'display-low-hz' {param($s) Fill-QARow $s mixed_dpi_high_refresh @{first_scale_percent=100;second_scale_percent=150;first_hz=60;second_hz=59.94}} $true mixed_dpi_high_refresh required_conditions_missing
    Parity-QA 'display-same-scale' {param($s) Fill-QARow $s mixed_dpi_high_refresh @{first_scale_percent=100;second_scale_percent=100;first_hz=60;second_hz=144}} $true mixed_dpi_high_refresh required_conditions_missing
    Parity-QA 'display-scale-underflow' {param($s) Fill-QARow $s mixed_dpi_high_refresh @{first_scale_percent=49;second_scale_percent=150;first_hz=60;second_hz=144}} $false
    Parity-QA 'display-hz-overflow' {param($s) Fill-QARow $s mixed_dpi_high_refresh @{first_scale_percent=100;second_scale_percent=150;first_hz=60;second_hz=2001}} $false
}
Case-QA 'clean_win11_sleep_and_tray_results_remain_independent' {
    Parity-QA 'clean-no-installation-condition' {param($s) Fill-QARow $s clean_win11 @{clean_x64_installation=$false}} $true clean_win11 required_conditions_missing
    Parity-QA 'clean-schema-win11-fixture' {param($s) Fill-QARow $s clean_win11 @{}; $s['target']['windows_client']='Windows 11';$s['target']['build']=26100} $true clean_win11 observed_pass_for_review
    Parity-QA 'sleep-no-physical-wake' {param($s) Fill-QARow $s real_sleep @{machine_slept_and_woke=$false;countdown_alerts=1;repeated_alerts_after_restart=0}} $true real_sleep required_conditions_missing
    Parity-QA 'sleep-good-fixture' {param($s) Fill-QARow $s real_sleep @{countdown_alerts=1;repeated_alerts_after_restart=0}} $true real_sleep observed_pass_for_review
    Parity-QA 'sleep-repeated-alert' {param($s) Fill-QARow $s real_sleep @{countdown_alerts=1;repeated_alerts_after_restart=1}} $true real_sleep observed_failure
    Parity-QA 'tray-no-third-party' {param($s) Fill-QARow $s third_party_tray @{third_party_item_selected=$false}} $true third_party_tray required_conditions_missing
    Parity-QA 'tray-focus-failure' {param($s) Fill-QARow $s third_party_tray @{escape_restored_focus=$false}} $true third_party_tray observed_failure
}
Case-QA 'reject_type_coercion_negative_fractional_and_large_counts' {
    Parity-QA 'bool-string' {param($s) Fill-QARow $s wifi @{physical_adapter='true'}} $false
    Parity-QA 'bool-integer' {param($s) Fill-QARow $s wifi @{physical_adapter=1}} $false
    Parity-QA 'count-string' {param($s) Fill-QARow $s wifi @{dock_count='0'}} $false
    Parity-QA 'count-negative' {param($s) Fill-QARow $s wifi @{dock_count=-1}} $false
    Parity-QA 'count-fraction' {param($s) Fill-QARow $s wifi @{dock_count=0.5}} $false
    Parity-QA 'count-overflow' {param($s) Fill-QARow $s wifi @{dock_count=100001}} $false
    Parity-QA 'count-bool' {param($s) Fill-QARow $s wifi @{dock_count=$true}} $false
    Parity-QA 'count-upper-bound' {param($s) Fill-QARow $s wifi @{dock_count=100000;settings_count=100000}} $true wifi observed_pass_for_review
}
Case-QA 'reject_future_corrupt_wrong_candidate_and_private_extra_fields' {
    Parity-QA 'future-format' {param($s) $s['format']='HarborDock.physical-field-sheet.v2'} $false
    Parity-QA 'wrong-candidate' {param($s) $s['candidate']['version']='HarborDesk Dock 0.6.0-preview.24'} $false
    Parity-QA 'extra-ssid' {param($s) $s['checks']['wifi']['values'].Add('ssid','QA-PRIVATE-MUST-NOT-ECHO')} $false
    Parity-QA 'extra-user' {param($s) $s['target'].Add('username','QA-PRIVATE-MUST-NOT-ECHO')} $false
    Parity-QA 'target-bad-date' {param($s) Fill-QARow $s third_party_tray @{};$s['target']['observed_on']='2026-02-30'} $false
    Parity-QA 'target-bad-architecture' {param($s) Fill-QARow $s third_party_tray @{};$s['target']['architecture']='AMD64'} $false
    Parity-QA 'target-wrong-hash' {param($s) Fill-QARow $s third_party_tray @{};$s['target']['actual_exe_sha256']=('1'*64)} $false
    Parity-QA 'unobserved-nonnull' {param($s) $s['checks']['wifi']['values']['dock_count']=0} $false
}
Case-QA 'strict_json_bounds_duplicate_keys_no_mutation' {
    $texts=[ordered]@{duplicate='{"x":1,"x":2}';trailing='{} false';leadingzero='01';nonfinite='1e999';surrogate='"\ud800"';comment='/*x*/{}';depth=('['*14+'0'+']'*14);size=(' '*16385)}
    foreach ($key in $texts.Keys) {
        $text=$texts[$key]
        Expect-QAFailure { & $module {param($t) Parse-FSJson $t} $text } 'FIELD_JSON_INVALID'
        [void]$script:StrictJson.Add([ordered]@{name=$key;rejected=$true})
    }
    $path=Join-Path $fixtures 'invalid-utf8.json';[IO.File]::WriteAllBytes($path,[byte[]](123,255,125))
    $before=Hash-QA $path; $mtime=[IO.File]::GetLastWriteTimeUtc($path)
    Expect-QAFailure { Test-HarborFieldSheet -Preview 25 -InputSheet $path } 'FIELD_JSON_INVALID'
    Assert-QA ((Hash-QA $path) -ceq $before -and [IO.File]::GetLastWriteTimeUtc($path) -eq $mtime)
}
Case-QA 'mismatched_executable_never_runs_and_has_no_output' {
    $dir=Join-Path $fixtures 'mismatched';[void][IO.Directory]::CreateDirectory($dir)
    $fake=Join-Path $dir 'HarborDock.exe';[IO.File]::WriteAllBytes($fake,[Text.Encoding]::ASCII.GetBytes('NOT-AN-EXECUTABLE'))
    $output=Join-Path $dir 'must-not-exist.json'
    Expect-QAFailure { New-HarborFieldSheet -Preview 25 -ExePath $fake -OutputSheet $output } 'FIELD_EXE_MISMATCH'
    Assert-QA (-not [IO.File]::Exists($output))
}
Case-QA 'relative_unicode_space_hash_percent_paths' {
    $nested=Join-Path $fixtures '中文 空格 # %';[void][IO.Directory]::CreateDirectory($nested)
    Push-Location $nested
    try {
        [void](New-HarborFieldSheet -Preview 24 -ExePath $Exe24 -OutputSheet '.\空白 # %.json')
        $r=Test-HarborFieldSheet -Preview 24 -InputSheet '.\空白 # %.json'
        Assert-QA ($r.by_check.wifi -ceq 'not_tested')
    } finally { Pop-Location }
}

$failed=@($script:Cases | Where-Object {-not $_.passed}).Count
$hostSheet=if ([IO.File]::Exists($blank25)) {Read-QASheet $blank25} else {$null}
$states=[ordered]@{}
foreach ($name in @('clean_win11','mixed_dpi_high_refresh','real_sleep','third_party_tray','wifi','classic_bluetooth')) {$states[$name]='not_tested'}
$receipt=[ordered]@{format='HarborDock.field-sheet-tool-qa.v1';host_version=$PSVersionTable.PSVersion.ToString();host_edition=$PSVersionTable.PSEdition;
    passed=($failed -eq 0);passed_cases=($script:Cases.Count-$failed);failed_cases=$failed;cases=@($script:Cases.ToArray());parity_fixtures=@($script:Parity.ToArray());strict_json=@($script:StrictJson.ToArray());
    physical_field_observations=$states;product_executions=0;target=$(if ($null -ne $hostSheet) {$hostSheet['target']} else {$null})}
Save-QASheet (Join-Path $qaOut 'test-result.json') $receipt
[Console]::OutputEncoding=New-Object Text.UTF8Encoding($false)
[Console]::WriteLine((ConvertTo-Json -Depth 12 -InputObject $receipt))
if ($failed -ne 0) {exit 1}
