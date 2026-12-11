#requires -Version 5.1
[CmdletBinding()]
param(
    [Parameter(Mandatory=$true)][string]$ObservationJson,
    [Parameter(Mandatory=$true)][ValidateSet('Yes','No','NotTested')][string]$CorrectMenu,
    [Parameter(Mandatory=$true)][ValidateSet('Yes','No','NotTested')][string]$EscapeUsed,
    [Parameter(Mandatory=$true)][ValidateSet('Yes','No','NotTested')][string]$FocusReturned,
    [Parameter(Mandatory=$true)][string]$OutputJson
)
. (Join-Path $PSScriptRoot 'Common.ps1')
$result = [ordered]@{
    format='HarborDock.tray-menu-field-confirmation.v1'; result='error'; reason=$null
    exe_sha256=$null; observation_sha256=$null
    operator_confirmation=[ordered]@{correct_third_party_menu=$null; escape_key_used=$null; focus_restored=$null}
    confirmation_source='explicit_operator_parameters'; field_status='not_tested'
}
$stream = $null
$code = 3
try {
    $inputPath = Assert-TrayLocalPath $ObservationJson $true
    if ((Get-Item -LiteralPath $inputPath).Length -gt 65536) { Stop-TrayCheck 'invalid_observation_report' }
    $inputSha = Get-TraySha $inputPath
    $r = [IO.File]::ReadAllText($inputPath, [Text.Encoding]::UTF8) | ConvertFrom-Json -ErrorAction Stop
    if ($r.format -cne 'HarborDock.tray-menu-field-observation.v1' -or $r.exe_sha256 -cnotmatch '^[a-f0-9]{64}$' -or $r.field_status -cne 'not_tested') { Stop-TrayCheck 'invalid_observation_report' }
    if ($r.result -cne 'pending_field_confirmation') { Stop-TrayCheck 'observation_not_confirmable' }
    foreach ($name in @('sequence_complete','observation_requested','cleanup_ok')) {
        if ($r.$name -isnot [bool]) { Stop-TrayCheck 'invalid_observation_report' }
    }
    if ($r.result -cne 'pending_field_confirmation' -or $r.sequence_complete -cne $true -or $r.observation_requested -cne $true -or $r.cleanup_ok -cne $true) { Stop-TrayCheck 'observation_not_confirmable' }
    $fieldNames = @($r.field_values.PSObject.Properties | ForEach-Object { $_.Name } | Sort-Object)
    if (($fieldNames -join ',') -cne 'application_menu_opened,escape_restored_focus,third_party_item_selected') { Stop-TrayCheck 'invalid_observation_report' }
    $expectedObserved = @('control_center','shell_tray_focus','native_popup','menu_disappeared','focus_returned')
    foreach ($name in $expectedObserved) {
        if ($r.observed.$name -isnot [bool] -or !$r.observed.$name) { Stop-TrayCheck 'invalid_observation_report' }
    }
    foreach ($name in @('control_center_process_matches','third_party_process_matches','shell_process_pinned')) {
        if ($r.process_identity_checks.$name -isnot [bool] -or !$r.process_identity_checks.$name) { Stop-TrayCheck 'invalid_observation_report' }
    }
    foreach ($property in $r.field_values.PSObject.Properties) { if ($null -ne $property.Value) { Stop-TrayCheck 'invalid_observation_report' } }
    if ($null -ne $r.escape_observed) { Stop-TrayCheck 'invalid_observation_report' }
    $values = @($CorrectMenu, $EscapeUsed, $FocusReturned)
    $keys = @('correct_third_party_menu','escape_key_used','focus_restored')
    for ($i=0; $i -lt 3; $i++) {
        $result.operator_confirmation[$keys[$i]] = $(if ($values[$i] -eq 'NotTested') { $null } else { $values[$i] -eq 'Yes' })
    }
    $result.exe_sha256 = $r.exe_sha256
    $result.observation_sha256 = $inputSha
    $result.result = 'operator_recorded_for_review'
    $stream = Open-TrayReport $OutputJson @($inputPath)
    if ((Get-TraySha $inputPath) -cne $inputSha) { Stop-TrayCheck 'invalid_observation_report' }
    $code = 0
} catch { $result.result='error'; $result.reason=Get-TrayErrorCode $_ }
finally {
    try { Write-TrayReport $stream $result }
    catch { [Console]::Error.WriteLine('report_write_failed'); $code=3 }
}
exit $code
