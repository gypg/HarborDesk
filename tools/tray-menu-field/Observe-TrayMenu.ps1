#requires -Version 5.1
[CmdletBinding()]
param(
    [Parameter(Mandatory=$true)][string]$CandidateExe,
    [Parameter(Mandatory=$true)][string]$CandidateSha256,
    [Parameter(Mandatory=$true)][long]$ControlCenterPid,
    [Parameter(Mandatory=$true)][string]$ThirdPartyExe,
    [Parameter(Mandatory=$true)][string]$ThirdPartySha256,
    [Parameter(Mandatory=$true)][long]$ThirdPartyPid,
    [Parameter(Mandatory=$true)][string]$OutputJson,
    [switch]$Observe,
    [int]$Seconds = 60
)
. (Join-Path $PSScriptRoot 'Common.ps1')
$report = New-TrayReport ([bool]$Observe)
$stream = $null
$code = 3
try {
    if ($CandidateSha256 -cnotmatch '^[a-fA-F0-9]{64}$' -or $ThirdPartySha256 -cnotmatch '^[a-fA-F0-9]{64}$') { Stop-TrayCheck 'invalid_sha256' }
    if ($ControlCenterPid -le 4 -or $ControlCenterPid -gt 4294967295 -or $ThirdPartyPid -le 4 -or $ThirdPartyPid -gt 4294967295) { Stop-TrayCheck 'invalid_pid' }
    if ($ControlCenterPid -eq $ThirdPartyPid) { Stop-TrayCheck 'same_process_roles' }
    if ($Seconds -lt 1 -or $Seconds -gt 300) { Stop-TrayCheck 'invalid_seconds' }
    $exe = Assert-TrayLocalPath $CandidateExe $true
    $third = Assert-TrayLocalPath $ThirdPartyExe $true
    if ([string]::Equals($exe, $third, [StringComparison]::OrdinalIgnoreCase) -or $CandidateSha256 -eq $ThirdPartySha256) { Stop-TrayCheck 'identical_inputs' }
    if ((Get-TraySha $exe) -cne $CandidateSha256.ToLowerInvariant() -or (Get-TraySha $third) -cne $ThirdPartySha256.ToLowerInvariant()) { Stop-TrayCheck 'input_hash_mismatch' }
    $report.exe_sha256 = $CandidateSha256.ToLowerInvariant()
    $report.third_party_sha256 = $ThirdPartySha256.ToLowerInvariant()
    $report.candidate_file_matches = $true
    $report.third_party_file_matches = $true
    $stream = Open-TrayReport $OutputJson @($exe, $third)
    if ($Observe) {
        Import-TrayObserver
        [Console]::Error.WriteLine('请自愿手动操作：控制中心→系统托盘→指定应用的原生菜单→Esc→检查焦点。工具只观察，结束后另行逐项确认。')
        $observed = [HarborDesk.TrayField.Observer]::Run($exe, $report.exe_sha256, [uint32]$ControlCenterPid, $third, $report.third_party_sha256, [uint32]$ThirdPartyPid, $Seconds)
        foreach ($key in $observed.Keys) { $report[$key] = $observed[$key] }
    }
    if ((Get-TraySha $exe) -cne $report.exe_sha256 -or (Get-TraySha $third) -cne $report.third_party_sha256) {
        $report.result = 'error'; $report.reason = 'image_changed'
    }
    if ($report.result -eq 'prepared') { $code = 0 }
    elseif ($report.result -in @('pending_field_confirmation','incomplete')) { $code = 2 }
} catch {
    $report.result = 'error'; $report.reason = Get-TrayErrorCode $_
} finally {
    try { Write-TrayReport $stream $report }
    catch { [Console]::Error.WriteLine('report_write_failed'); $code = 3 }
}
exit $code
