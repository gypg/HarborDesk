#requires -Version 5.1
[CmdletBinding()]
param(
    [Parameter(Mandatory=$true)][string]$Release19Zip,
    [Parameter(Mandatory=$true)][ValidatePattern('^[a-fA-F0-9]{64}$')][string]$Release19SHA256,
    [Parameter(Mandatory=$true)][string]$Release20Zip,
    [Parameter(Mandatory=$true)][ValidatePattern('^[a-fA-F0-9]{64}$')][string]$Release20SHA256
)

Set-StrictMode -Version 3.0
$ErrorActionPreference = 'Stop'
$script:Assertions = 0
$script:Repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).ProviderPath
$script:Installer = Join-Path $PSScriptRoot 'HarborDock-UserInstall.ps1'
$script:PowerShellExe = if ($PSVersionTable.PSEdition -eq 'Core') {
    Join-Path $PSHOME 'pwsh.exe'
} else {
    Join-Path $PSHOME 'powershell.exe'
}

function Assert-True([bool]$Condition, [string]$Message) {
    $script:Assertions++
    if (-not $Condition) { throw "Assertion failed: $Message" }
}

function Invoke-Installer([string]$LocalAppData, [string[]]$Arguments) {
    $all = @('-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', $script:Installer) + $Arguments
    $psi = [Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $script:PowerShellExe
    $psi.Arguments = ($all | ForEach-Object { '"' + [string]$_ + '"' }) -join ' '
    $psi.WorkingDirectory = $script:Repo
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.EnvironmentVariables['LOCALAPPDATA'] = $LocalAppData
    $process = [Diagnostics.Process]::new()
    $process.StartInfo = $psi
    try {
        if (-not $process.Start()) { throw 'Could not start installer test process' }
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit(90000)) {
            $process.Kill()
            throw 'Installer test process timed out'
        }
        $null = $stdout.Wait(5000)
        $null = $stderr.Wait(5000)
        return [pscustomobject]@{ ExitCode = $process.ExitCode; Stdout = $stdout.Result.Trim(); Stderr = $stderr.Result.Trim() }
    } finally { $process.Dispose() }
}

function Invoke-ExpectedSuccess([string]$LocalAppData, [string[]]$Arguments) {
    $result = Invoke-Installer $LocalAppData $Arguments
    Assert-True ($result.ExitCode -eq 0) "Installer command succeeded [$($Arguments -join ' ')]: $($result.Stderr)"
    try { return ($result.Stdout | ConvertFrom-Json -ErrorAction Stop) }
    catch { throw "Installer did not return JSON: $($result.Stdout)" }
}

function Invoke-ExpectedFailure([string]$LocalAppData, [string[]]$Arguments) {
    $result = Invoke-Installer $LocalAppData $Arguments
    Assert-True ($result.ExitCode -ne 0) 'Invalid operation was rejected'
    Assert-True (-not [string]::IsNullOrWhiteSpace($result.Stderr)) 'Rejected operation reported a reason'
    return $result
}

function New-TestLocal([string]$Base, [string]$Name) {
    $local = Join-Path (Join-Path $Base $Name) 'Local'
    [void][IO.Directory]::CreateDirectory($local)
    return $local
}

function Get-InstallRoot([string]$Local) { return Join-Path (Join-Path $Local 'Programs') 'HarborDock' }

function Get-NormalizedFullPath([string]$Path) {
    return [IO.Path]::GetFullPath($Path).TrimEnd('\')
}

function Assert-NoReparseTree([string]$Directory) {
    $pending = [Collections.Generic.Stack[string]]::new()
    $pending.Push($Directory)
    while ($pending.Count -gt 0) {
        $current = $pending.Pop()
        $attributes = [IO.File]::GetAttributes($current)
        if (($attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
            throw 'Refusing test cleanup because its temporary tree contains a reparse point'
        }
        if (($attributes -band [IO.FileAttributes]::Directory) -ne 0) {
            foreach ($item in (Get-ChildItem -LiteralPath $current -Force)) {
                $pending.Push($item.FullName)
            }
        }
    }
}

function Remove-TestJunction([string]$LinkPath, [string]$ExpectedTarget, [string]$TempRoot) {
    $link = Get-NormalizedFullPath $LinkPath
    $target = Get-NormalizedFullPath $ExpectedTarget
    $root = Get-NormalizedFullPath $TempRoot
    if (-not $link.StartsWith($root + '\', [StringComparison]::OrdinalIgnoreCase) -or
        -not $target.StartsWith($root + '\', [StringComparison]::OrdinalIgnoreCase)) {
        throw 'Refusing test cleanup of a junction outside this invocation temporary directory'
    }
    $attributes = [IO.File]::GetAttributes($link)
    if (($attributes -band [IO.FileAttributes]::ReparsePoint) -eq 0 -or
        ($attributes -band [IO.FileAttributes]::Directory) -eq 0) {
        throw 'Refusing test cleanup because the recorded junction is no longer the expected reparse directory'
    }
    $targetAttributes = [IO.File]::GetAttributes($target)
    if (($targetAttributes -band [IO.FileAttributes]::ReparsePoint) -ne 0 -or
        ($targetAttributes -band [IO.FileAttributes]::Directory) -eq 0) {
        throw 'Refusing test cleanup because the junction target is not a plain test directory'
    }
    [IO.Directory]::Delete($link, $false)
    if ($null -ne (try { [IO.File]::GetAttributes($link) } catch [IO.FileNotFoundException] { $null } catch [IO.DirectoryNotFoundException] { $null })) {
        throw 'Test junction remains after removing the link itself'
    }
}

$zip19 = (Resolve-Path -LiteralPath $Release19Zip).ProviderPath
$zip20 = (Resolve-Path -LiteralPath $Release20Zip).ProviderPath
$tempGuid = [guid]::NewGuid().ToString('N')
$tempParent = Get-NormalizedFullPath ([IO.Path]::GetTempPath())
$temp = Join-Path $tempParent ('harbordock-user-install-test-' + $tempGuid)
[void][IO.Directory]::CreateDirectory($temp)
$junctionPath = $null
$foreignTarget = $null
try {
    $local = New-TestLocal $temp 'flow'
    $sentinelDir = Join-Path $local 'HarborDesk'
    [void][IO.Directory]::CreateDirectory($sentinelDir)
    $sentinel = Join-Path $sentinelDir 'user-config-sentinel.txt'
    [IO.File]::WriteAllText($sentinel, 'preserve-user-config-v1', [Text.Encoding]::UTF8)

    $emptyStatus = Invoke-ExpectedSuccess $local @('Status')
    Assert-True ($emptyStatus.Action -eq 'Status' -and $emptyStatus.InstalledVersions.Count -eq 0) 'Empty status does not create an installation'
    $emptyUninstall = Invoke-ExpectedSuccess $local @('Uninstall')
    Assert-True (-not $emptyUninstall.Removed -and -not (Test-Path -LiteralPath (Get-InstallRoot $local))) 'Empty uninstall is a no-op'

    $badHash = '0' * 64
    $null = Invoke-ExpectedFailure $local @('Install', $zip19, $badHash)
    Assert-True (-not (Test-Path -LiteralPath (Get-InstallRoot $local))) 'Bad package hash creates no install directory'

    $install19 = Invoke-ExpectedSuccess $local @('Install', $zip19, $Release19SHA256)
    Assert-True ($install19.ActiveVersion -eq '0.6.0-preview.19') 'Version .19 installs as active'
    Assert-True (@($install19.InstalledVersions).Count -eq 1) 'Initial install contains one version'
    $version19 = Invoke-ExpectedSuccess $local @('Launch', '-VersionOnly')
    Assert-True ($version19.Version -eq 'HarborDesk Dock 0.6.0-preview.19') 'Installed .19 starts and reports --version'

    $null = Invoke-ExpectedFailure $local @('Upgrade', $zip20, $badHash)
    $still19 = Invoke-ExpectedSuccess $local @('Status')
    Assert-True ($still19.ActiveVersion -eq '0.6.0-preview.19') 'Rejected upgrade leaves the active version unchanged'
    $upgrade20 = Invoke-ExpectedSuccess $local @('Upgrade', $zip20, $Release20SHA256)
    Assert-True ($upgrade20.ActiveVersion -eq '0.6.0-preview.20' -and @($upgrade20.InstalledVersions).Count -eq 2) 'Version .20 upgrades side-by-side'
    $version20 = Invoke-ExpectedSuccess $local @('Launch', '-VersionOnly')
    Assert-True ($version20.Version -eq 'HarborDesk Dock 0.6.0-preview.20') 'Upgraded .20 starts and reports --version'

    $rollback19 = Invoke-ExpectedSuccess $local @('Rollback')
    Assert-True ($rollback19.ActiveVersion -eq '0.6.0-preview.19') 'Rollback selects .19'
    $rollback20 = Invoke-ExpectedSuccess $local @('Rollback')
    Assert-True ($rollback20.ActiveVersion -eq '0.6.0-preview.20') 'Rollback history can switch back to .20'
    $null = Invoke-ExpectedSuccess $local @('Rollback')
    $removed = Invoke-ExpectedSuccess $local @('Uninstall')
    Assert-True ($removed.Removed -and -not (Test-Path -LiteralPath (Get-InstallRoot $local))) 'Uninstall removes only the owned install tree'
    Assert-True ([IO.File]::ReadAllText($sentinel) -eq 'preserve-user-config-v1') 'Application configuration sentinel survives uninstall'

    # A directory at the managed path without the protected owner state is never adopted.
    $foreignLocal = New-TestLocal $temp 'foreign'
    $foreignRoot = Get-InstallRoot $foreignLocal
    [void][IO.Directory]::CreateDirectory($foreignRoot)
    $foreignMarker = Join-Path $foreignRoot 'keep.txt'
    [IO.File]::WriteAllText($foreignMarker, 'foreign-content')
    $null = Invoke-ExpectedFailure $foreignLocal @('Install', $zip19, $Release19SHA256)
    Assert-True ([IO.File]::ReadAllText($foreignMarker) -eq 'foreign-content') 'Foreign directory and contents remain unchanged'

    # Junctions are rejected before reading or deleting their target.
    $linkLocal = New-TestLocal $temp 'junction'
    $programs = Join-Path $linkLocal 'Programs'
    [void][IO.Directory]::CreateDirectory($programs)
    $foreignTarget = Join-Path $temp 'junction-target'
    [void][IO.Directory]::CreateDirectory($foreignTarget)
    $junctionMarker = Join-Path $foreignTarget 'keep.txt'
    [IO.File]::WriteAllText($junctionMarker, 'junction-target-content')
    $junctionPath = Get-InstallRoot $linkLocal
    $null = New-Item -ItemType Junction -Path $junctionPath -Target $foreignTarget
    $null = Invoke-ExpectedFailure $linkLocal @('Status')
    Assert-True ([IO.File]::ReadAllText($junctionMarker) -eq 'junction-target-content') 'Junction target remains unchanged'
    [IO.Directory]::Delete($junctionPath, $false)
    $junctionPath = $null

    # A protected-state byte change must fail closed and preserve the damaged bytes.
    $tamperLocal = New-TestLocal $temp 'tamper'
    $null = Invoke-ExpectedSuccess $tamperLocal @('Install', $zip19, $Release19SHA256)
    $statePath = Join-Path (Get-InstallRoot $tamperLocal) 'state.bin'
    $stateBytes = [IO.File]::ReadAllBytes($statePath)
    $stateBytes[0] = [byte]($stateBytes[0] -bxor 0x5a)
    [IO.File]::WriteAllBytes($statePath, $stateBytes)
    $damagedBefore = [Convert]::ToBase64String([IO.File]::ReadAllBytes($statePath))
    $null = Invoke-ExpectedFailure $tamperLocal @('Status')
    $damagedAfter = [Convert]::ToBase64String([IO.File]::ReadAllBytes($statePath))
    Assert-True ($damagedAfter -ceq $damagedBefore -and (Test-Path -LiteralPath (Get-InstallRoot $tamperLocal))) 'Tampered ownership state is refused and left byte-for-byte intact'

    [pscustomobject]@{
        result = 'passed'
        powershell = $PSVersionTable.PSVersion.ToString()
        assertions = $script:Assertions
        scenarios = @('install-version-check', 'side-by-side-upgrade', 'rollback-roundtrip', 'uninstall-config-preserved', 'bad-hash', 'failed-upgrade-keeps-active', 'foreign-directory', 'junction', 'tampered-state')
    } | ConvertTo-Json -Depth 4 -Compress
} finally {
    $resolvedTemp = Get-NormalizedFullPath $temp
    $expectedTemp = Get-NormalizedFullPath (Join-Path $tempParent ('harbordock-user-install-test-' + $tempGuid))
    $resolvedParent = Get-NormalizedFullPath ([IO.Path]::GetDirectoryName($resolvedTemp))
    if ($resolvedTemp -cne $expectedTemp -or $resolvedParent -cne $tempParent -or
        (Split-Path -Leaf $resolvedTemp) -cne ('harbordock-user-install-test-' + $tempGuid) -or
        $tempGuid -cnotmatch '^[a-f0-9]{32}$') {
        throw 'Refusing test cleanup: temporary directory does not match this invocation GUID under the system temp directory'
    }
    if (-not (Test-Path -LiteralPath $resolvedTemp -PathType Container)) {
        throw 'Refusing test cleanup: invocation temporary directory is missing'
    }
    $tempAttributes = [IO.File]::GetAttributes($resolvedTemp)
    if (($tempAttributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
        throw 'Refusing test cleanup: invocation temporary directory is a reparse point'
    }
    if ($junctionPath) {
        Remove-TestJunction $junctionPath $foreignTarget $resolvedTemp
    }
    Assert-NoReparseTree $resolvedTemp
    Remove-Item -LiteralPath $resolvedTemp -Recurse -Force
}
