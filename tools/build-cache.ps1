[CmdletBinding()]
param(
    [ValidateSet('Status', 'Verify', 'Clean')]
    [string]$Action = 'Status',
    [string]$CacheId,
    [string]$EvidenceRoot,
    [string]$CacheLedgerRoot,
    [switch]$Json
)

$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSScriptRoot 'BuildGuard.psm1') -Force
$roots = Get-HarborDefaultRoots -EvidenceRoot $EvidenceRoot -CacheLedgerRoot $CacheLedgerRoot

if ($Action -eq 'Status') {
    $rows = @(Get-HarborRegisteredCaches -LedgerRoot $roots.LedgerRoot -IncludeSize)
    if ($Json) {
        ConvertTo-Json -InputObject @($rows) -Depth 8
    } else {
        $rows | Select-Object cache_id, exists, active,
            @{Name='GiB'; Expression={ if ($null -eq $_.bytes) { $null } else { [math]::Round($_.bytes / 1GB, 3) } }},
            files, target_dir | Format-Table -AutoSize
    }
    exit 0
}

if ($Action -eq 'Verify') {
    $results = @(Test-HarborEvidence -EvidenceRoot $roots.EvidenceRoot -LedgerRoot $roots.LedgerRoot)
    if ($Json) {
        ConvertTo-Json -InputObject @($results) -Depth 8
    } else {
        $results | Select-Object kind, passed, path, @{Name='errors'; Expression={ $_.errors -join '; ' }} |
            Format-Table -AutoSize
    }
    if (@($results | Where-Object { !$_.passed }).Count -gt 0) { exit 1 }
    exit 0
}

if ([string]::IsNullOrWhiteSpace($CacheId)) {
    throw 'Clean requires -CacheId.'
}
$sourceRoot = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$result = Remove-HarborRegisteredCache -CacheId $CacheId -SourceRoot $sourceRoot `
    -EvidenceRoot $roots.EvidenceRoot -LedgerRoot $roots.LedgerRoot
if ($Json) {
    ConvertTo-Json -InputObject $result -Depth 8
} else {
    $result | Format-List
}
exit 0
