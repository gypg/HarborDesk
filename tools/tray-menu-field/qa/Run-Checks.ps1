#requires -Version 5.1
param([Parameter(Mandatory=$true)][string]$OutputJson)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
. (Join-Path $root 'Common.ps1')
$r = [ordered]@{format='HarborDock.tray-menu-field-qa.v1'; result='error'; reason=$null; host_version=$PSVersionTable.PSVersion.ToString(); field_status='not_tested'}
$stream = $null
$code = 1
try {
    $stream = Open-TrayReport $OutputJson @()
    $sources = @((Join-Path $root 'TrayMenuObserver.cs'), (Join-Path $PSScriptRoot 'ContractTests.cs'), (Join-Path $PSScriptRoot 'NativeFixture.cs'))
    $text = ($sources | ForEach-Object { [IO.File]::ReadAllText($_, [Text.Encoding]::UTF8) }) -join "`n"
    Add-Type -TypeDefinition $text -ErrorAction Stop
    $r['contracts'] = [HarborDesk.TrayField.QA.Contracts]::RunAll()
    $r['native_fixture'] = [HarborDesk.TrayField.QA.Fixture]::Run()
    $r.result = 'qa_checks_complete_cleanup_pending'; $code = 0
} catch {
    $r.reason = 'qa_failed'
    # Only fixture's closed test labels, never runtime exception text.
    $exception = $_.Exception
    while ($exception) {
        if ($exception -is [HarborDesk.TrayField.Fault]) { $r.reason = $exception.Code; break }
        $exception = $exception.InnerException
    }
} finally { Write-TrayReport $stream $r }
exit $code
