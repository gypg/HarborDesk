#requires -Version 5.1
[CmdletBinding()]
param(
    [Parameter(Mandatory=$true)][Alias('Release19Zip')][string]$PreviousZip,
    [Parameter(Mandatory=$true)][Alias('Release19SHA256')][ValidatePattern('^[a-fA-F0-9]{64}$')][string]$PreviousSHA256,
    [Parameter(Mandatory=$true)][Alias('Release20Zip')][string]$NextZip,
    [Parameter(Mandatory=$true)][Alias('Release20SHA256')][ValidatePattern('^[a-fA-F0-9]{64}$')][string]$NextSHA256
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
    $all = @('-NoProfile', '-NonInteractive', '-File', $script:Installer) + $Arguments + @('-RegistryPrefix', "Software\HarborDock.InstallQA-$tempGuid")
    $psi = [Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $script:PowerShellExe
    $psi.Arguments = ($all | ForEach-Object { '"' + [string]$_ + '"' }) -join ' '
    $psi.WorkingDirectory = $script:Repo
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.EnvironmentVariables['LOCALAPPDATA'] = $LocalAppData
    $psi.EnvironmentVariables['APPDATA'] = Join-Path (Split-Path -Parent $LocalAppData) 'Roaming'
    $psi.EnvironmentVariables['HARBORDOCK_WALLPAPER_LIBRARY'] = Join-Path $LocalAppData 'wallpapers'
    $psi.EnvironmentVariables['TMP'] = $temp
    $psi.EnvironmentVariables['TEMP'] = $temp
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

function Read-TestRunValue([string]$Prefix) {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($Prefix + '\Run', $false)
    if ($null -eq $key) { return $null }
    try { return $key.GetValue('HarborDesk', $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames) }
    finally { $key.Dispose() }
}

function Write-TestRunValue([string]$Prefix, [string]$Value) {
    $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey($Prefix + '\Run', $true)
    try { $key.SetValue('HarborDesk', $Value, [Microsoft.Win32.RegistryValueKind]::String) }
    finally { $key.Dispose() }
}

function Remove-TestRunValue([string]$Prefix) {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($Prefix + '\Run', $true)
    if ($null -eq $key) { return }
    try { $key.DeleteValue('HarborDesk', $false) }
    finally { $key.Dispose() }
}

$previous = (Resolve-Path -LiteralPath $PreviousZip).ProviderPath
$next = (Resolve-Path -LiteralPath $NextZip).ProviderPath
$verifier = Join-Path $script:Repo 'tools\verify-portable.ps1'
$first = & $verifier $previous $PreviousSHA256
$second = & $verifier $next $NextSHA256
$original = $first.Version.Substring('HarborDesk Dock '.Length)
$updated = $second.Version.Substring('HarborDesk Dock '.Length)
Assert-True ($original -cne $updated) 'Two different versions are required'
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
    $roaming = Join-Path (Split-Path -Parent $local) 'Roaming\HarborDesk'
    [void][IO.Directory]::CreateDirectory($roaming)
    $roamingSentinel = Join-Path $roaming 'user-config-sentinel.txt'
    [IO.File]::WriteAllText($roamingSentinel, 'preserve-roaming-config', [Text.Encoding]::UTF8)

    $emptyStatus = Invoke-ExpectedSuccess $local @('Status')
    Assert-True ($emptyStatus.Action -eq 'Status' -and $emptyStatus.InstalledVersions.Count -eq 0) 'Empty status does not create an installation'
    $emptyUninstall = Invoke-ExpectedSuccess $local @('Uninstall')
    Assert-True (-not $emptyUninstall.Removed -and -not (Test-Path -LiteralPath (Get-InstallRoot $local))) 'Empty uninstall is a no-op'

    $badHash = '0' * 64
    $null = Invoke-ExpectedFailure $local @('Install', $previous, $badHash)
    Assert-True (-not (Test-Path -LiteralPath (Get-InstallRoot $local))) 'Bad package hash creates no install directory'

    $installed = Invoke-ExpectedSuccess $local @('Install', $previous, $PreviousSHA256)
    Assert-True ($installed.ActiveVersion -ceq $original) 'Previous version installs as active'
    Assert-True (@($installed.InstalledVersions).Count -eq 1) 'Initial install contains one version'
    $launch = Invoke-ExpectedSuccess $local @('Launch', '-VersionOnly')
    Assert-True ($launch.Version -ceq $first.Version) 'Installed version reports --version'

    $null = Invoke-ExpectedFailure $local @('Upgrade', $next, $badHash)
    $forward = @('-ExpectedActiveVersion', $original, '-ExpectedNextVersion', $updated)
    $reverse = @('-ExpectedActiveVersion', $updated, '-ExpectedNextVersion', $original)
    $null = Invoke-ExpectedFailure $local (@('Upgrade', $next, $NextSHA256) + $reverse)
    $null = Invoke-ExpectedFailure $local (@('Upgrade', $previous, $PreviousSHA256) + $forward)
    $unchanged = Invoke-ExpectedSuccess $local @('Status')
    Assert-True ($unchanged.ActiveVersion -ceq $original) 'Rejected upgrades leave the active version unchanged'
    $upgraded = Invoke-ExpectedSuccess $local (@('Upgrade', $next, $NextSHA256) + $forward)
    Assert-True ($upgraded.ActiveVersion -ceq $updated -and @($upgraded.InstalledVersions).Count -eq 2) 'Upgrade installs side-by-side'
    $launch = Invoke-ExpectedSuccess $local @('Launch', '-VersionOnly')
    Assert-True ($launch.Version -ceq $second.Version) 'Upgraded version reports --version'
    $versions = Join-Path (Get-InstallRoot $local) 'versions'
    Assert-True ((Get-FileHash -LiteralPath "$versions\$original\HarborDock.exe").Hash -eq $first.ExeSHA256) 'Original EXE remains unchanged'
    Assert-True ((Get-FileHash -LiteralPath "$versions\$updated\HarborDock.exe").Hash -eq $second.ExeSHA256) 'New EXE matches the archive'
    $null = Invoke-ExpectedFailure $local (@('Rollback') + $forward)
    $rollback = Invoke-ExpectedSuccess $local (@('Rollback') + $reverse)
    Assert-True ($rollback.ActiveVersion -ceq $original) 'Rollback selects the previous version'
    $restored = Invoke-ExpectedSuccess $local (@('Rollback') + $forward)
    Assert-True ($restored.ActiveVersion -ceq $updated) 'Rollback history can switch forward again'
    $null = Invoke-ExpectedSuccess $local @('Rollback')
    $removed = Invoke-ExpectedSuccess $local @('Uninstall')
    Assert-True ($removed.Removed -and -not (Test-Path -LiteralPath (Get-InstallRoot $local))) 'Uninstall removes only the owned install tree'
    Assert-True ([IO.File]::ReadAllText($sentinel) -eq 'preserve-user-config-v1') 'Application configuration sentinel survives uninstall'
    Assert-True ([IO.File]::ReadAllText($roamingSentinel) -eq 'preserve-roaming-config') 'Roaming configuration survives uninstall'

    # A directory at the managed path without the protected owner state is never adopted.
    $foreignLocal = New-TestLocal $temp 'foreign'
    $foreignRoot = Get-InstallRoot $foreignLocal
    [void][IO.Directory]::CreateDirectory($foreignRoot)
    $foreignMarker = Join-Path $foreignRoot 'keep.txt'
    [IO.File]::WriteAllText($foreignMarker, 'foreign-content')
    $null = Invoke-ExpectedFailure $foreignLocal @('Install', $previous, $PreviousSHA256)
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
    $null = Invoke-ExpectedSuccess $tamperLocal @('Install', $previous, $PreviousSHA256)
    $statePath = Join-Path (Get-InstallRoot $tamperLocal) 'state.bin'
    $stateBytes = [IO.File]::ReadAllBytes($statePath)
    $stateBytes[0] = [byte]($stateBytes[0] -bxor 0x5a)
    [IO.File]::WriteAllBytes($statePath, $stateBytes)
    $damagedBefore = [Convert]::ToBase64String([IO.File]::ReadAllBytes($statePath))
    $null = Invoke-ExpectedFailure $tamperLocal @('Status')
    $damagedAfter = [Convert]::ToBase64String([IO.File]::ReadAllBytes($statePath))
    Assert-True ($damagedAfter -ceq $damagedBefore -and (Test-Path -LiteralPath (Get-InstallRoot $tamperLocal))) 'Tampered ownership state is refused and left byte-for-byte intact'

    # In-app autostart migration: legacy bare path -> upgraded --startup -> rolled-back bare path,
    # disabled entry stays off without resurrecting, and external commands are left untouched.
    $qaPrefix = "Software\HarborDock.InstallQA-$tempGuid"
    $startupLocal = New-TestLocal $temp 'startup'
    $startupVersions = Join-Path (Get-InstallRoot $startupLocal) 'versions'
    $prevExe = Join-Path (Join-Path $startupVersions $original) 'HarborDock.exe'
    $nextExe = Join-Path (Join-Path $startupVersions $updated) 'HarborDock.exe'
    $prevRunExpected = if ($original -match '^\d+\.\d+\.\d+$' -and [version]$original -ge [version]'1.0.9' -and ('"' + $prevExe + '"').Length -le 249) { '"' + $prevExe + '" --startup' } else { '"' + $prevExe + '"' }
    $nextRunExpected = if ($updated -match '^\d+\.\d+\.\d+$' -and [version]$updated -ge [version]'1.0.9' -and ('"' + $nextExe + '"').Length -le 249) { '"' + $nextExe + '" --startup' } else { '"' + $nextExe + '"' }
    $null = Invoke-ExpectedSuccess $startupLocal @('Install', $previous, $PreviousSHA256)
    Write-TestRunValue $qaPrefix ('"' + $prevExe + '"')
    $startupUp = Invoke-ExpectedSuccess $startupLocal (@('Upgrade', $next, $NextSHA256) + $forward)
    Assert-True ($startupUp.ActiveVersion -ceq $updated) 'Startup migration upgrade activates target version'
    Assert-True ((Read-TestRunValue $qaPrefix) -ceq $nextRunExpected) 'In-app legacy startup command upgrades to expected format'
    $startupBack = Invoke-ExpectedSuccess $startupLocal (@('Rollback') + $reverse)
    Assert-True ($startupBack.ActiveVersion -ceq $original) 'Startup migration rollback activates previous version'
    Assert-True ((Read-TestRunValue $qaPrefix) -ceq $prevRunExpected) 'Rollback restores startup command format for target version'
    Remove-TestRunValue $qaPrefix
    $startupOff = Invoke-ExpectedSuccess $startupLocal (@('Upgrade', $next, $NextSHA256) + $forward)
    Assert-True ($startupOff.ActiveVersion -ceq $updated) 'Upgrade succeeds after user disables startup entry'
    Assert-True ($null -eq (Read-TestRunValue $qaPrefix)) 'Upgrade does not resurrect a disabled startup entry'
    $startupStatus = Invoke-ExpectedSuccess $startupLocal @('Status')
    Assert-True (-not ($startupStatus.PSObject.Properties.Name -ccontains 'Integrations') -or -not [bool]$startupStatus.Integrations.StartupOwned) 'Disabled startup clears owned flag in state'
    $foreignCommand = '"C:\Outside\OtherApp.exe"'
    Write-TestRunValue $qaPrefix $foreignCommand
    $startupForeign = Invoke-ExpectedSuccess $startupLocal (@('Rollback') + $reverse)
    Assert-True ($startupForeign.ActiveVersion -ceq $original) 'Rollback succeeds when startup entry is unowned external command'
    Assert-True ((Read-TestRunValue $qaPrefix) -ceq $foreignCommand) 'External startup command is preserved untouched'
    Remove-TestRunValue $qaPrefix

    Assert-True ((Get-FileHash -LiteralPath $previous).Hash -eq $PreviousSHA256) 'Previous archive remains unchanged'
    Assert-True ((Get-FileHash -LiteralPath $next).Hash -eq $NextSHA256) 'New archive remains unchanged'
    [pscustomobject]@{
        result = 'passed'
        previous = $original
        next = $updated
        powershell = $PSVersionTable.PSVersion.ToString()
        assertions = $script:Assertions
        scenarios = @('install-version-check', 'side-by-side-upgrade', 'rollback-roundtrip', 'uninstall-config-preserved', 'bad-hash', 'failed-upgrade-keeps-active', 'stale-target', 'unexpected-package', 'foreign-directory', 'junction', 'tampered-state', 'in-app-startup-migration', 'startup-disabled-not-resurrected', 'startup-external-preserved')
    } | ConvertTo-Json -Depth 4 -Compress
} finally {
    if ($tempGuid -cmatch '^[a-f0-9]{32}$') {
        [Microsoft.Win32.Registry]::CurrentUser.DeleteSubKeyTree("Software\HarborDock.InstallQA-$tempGuid", $false)
    }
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
