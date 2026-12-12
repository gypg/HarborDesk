#requires -Version 5.1
[CmdletBinding()]
param(
    [string]$Action='guide', [string]$Preview='25',
    [string]$ExePath, [string]$Exe25, [string]$Exe24,
    [string]$InputSheet, [string]$OutputSheet, [string]$OutputReview,
    [string]$Check, [string]$Status, [string]$ValuesJson, [string]$ValuesFile,
    [switch]$PhysicalObservation
)
$ErrorActionPreference='Stop'
try {
    [Console]::OutputEncoding=New-Object Text.UTF8Encoding($false)
    Import-Module (Join-Path $PSScriptRoot 'FieldSheet.psm1') -Force -ErrorAction Stop
    switch -CaseSensitive ($Action) {
        'guide' { $result=Get-HarborFieldGuide -Check $Check }
        'verify-pair' { $result=Test-HarborFieldPair -Exe25 $Exe25 -Exe24 $Exe24 }
        'new' { $result=New-HarborFieldSheet -Preview $Preview -ExePath $ExePath -OutputSheet $OutputSheet }
        'review' { $result=Test-HarborFieldSheet -Preview $Preview -InputSheet $InputSheet -OutputReview $OutputReview }
        'record' { $result=Set-HarborFieldObservation -Preview $Preview -ExePath $ExePath -InputSheet $InputSheet -OutputSheet $OutputSheet -Check $Check -Status $Status -ValuesJson $ValuesJson -ValuesFile $ValuesFile -PhysicalObservation:$PhysicalObservation }
        default { throw 'FIELD_ACTION' }
    }
    [Console]::OutputEncoding=New-Object Text.UTF8Encoding($false)
    [Console]::WriteLine((ConvertTo-Json -InputObject $result -Depth 12))
    exit 0
} catch {
    # No raw exceptions, input JSON, filenames or paths enter diagnostics.
    $code='FIELD_IO_OR_RUNTIME_FAILURE'
    if ($_.Exception.Message -cmatch '^FIELD_[A-Z_]+$') { $code=$_.Exception.Message }
    [Console]::Error.WriteLine($code + '：请按 README 核对参数、文件及字段；源文件保持不变。')
    exit 1
}
