#requires -Version 5.1
<#
.SYNOPSIS
Tests the published installer-20.1 against the pinned .21/.22 portable pair.
.DESCRIPTION
Run this script once with powershell.exe and once with pwsh.exe. All installer
children receive private LOCALAPPDATA, APPDATA, TEMP and TMP directories. The
script writes one path-free JSON receipt to stdout after safe temp cleanup.
Release22Sums must contain the unchanged SHA256SUMS.txt bytes downloaded from:
https://raw.githubusercontent.com/gypg/HarborDesk/6419d504b35b29c879a1c8a42dbaa368404c1b51/SHA256SUMS.txt
.EXAMPLE
.\test-upgrade-pair.ps1 -InstallerZip <original-20.1.zip> -InstallerRoot <extracted-root> -Release21Zip <portable-21.zip> -Release22Zip <portable-22.zip> -Release22Sums <fixed-SHA256SUMS.txt>
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory=$true)][string]$InstallerZip,
    [Parameter(Mandatory=$true)][string]$InstallerRoot,
    [Parameter(Mandatory=$true)][string]$Release21Zip,
    [Parameter(Mandatory=$true)][string]$Release22Zip,
    [Parameter(Mandatory=$true)][string]$Release22Sums
)

Set-StrictMode -Version 3.0
$ErrorActionPreference = 'Stop'
$script:Assertions = 0
$script:Phase = 'input-verification'
$script:Stages = [Collections.Generic.List[object]]::new()
$script:Commands = 0
$script:InstallerHash = 'a396795852953c16fef571d905643185fd31c6117f66a6d978c6e07a7a76ae90'
$script:SumsHash = '81921b689bf288ce0628a5dd899640c994767902b99aa004e429fc604b57d074'
$script:Release22Commit = '6419d504b35b29c879a1c8a42dbaa368404c1b51'
$script:Packages = @(
    [pscustomobject]@{
        Version = '0.6.0-preview.21'
        Name = 'HarborDock-0.6.0-preview.21-windows-x64-candidate.zip'
        Path = $Release21Zip
        ZipSHA256 = '69d54e10548c82e7e1614b03d8a870e9b90be03e427d97f4c7915de7d9864817'
        ExeSHA256 = '5250bf15a00fa75d1e313a6b7fedb4c78dee20eeb5287fbdd4dbde194ca983b7'
    },
    [pscustomobject]@{
        Version = '0.6.0-preview.22'
        Name = 'HarborDock-0.6.0-preview.22-windows-x64-candidate.zip'
        Path = $Release22Zip
        ZipSHA256 = '42b5d7ccf6b05579441d427a7317f28176584970aae4ad3a85d30b14aeff5c7a'
        ExeSHA256 = 'c66b12baee5b9991e574b1f38c132fdfb0288104136104bdebb2b9dafd7be713'
    }
)
$script:PowerShellExe = Join-Path $PSHOME $(if ($PSVersionTable.PSEdition -eq 'Core') { 'pwsh.exe' } else { 'powershell.exe' })

function Assert-True([bool]$Condition, [string]$Message) {
    $script:Assertions++
    if (-not $Condition) { throw "Assertion failed: $Message" }
}

function Get-FullPath([string]$Path) {
    return [IO.Path]::GetFullPath($Path).TrimEnd('\')
}

function Assert-PlainPath([string]$Path) {
    $current = Get-FullPath $Path
    while ($current) {
        $attributes = [IO.File]::GetAttributes($current)
        Assert-True (($attributes -band [IO.FileAttributes]::ReparsePoint) -eq 0) 'Input and temp paths have no reparse ancestors'
        $current = [IO.Path]::GetDirectoryName($current)
    }
}

function Get-PlainFiles([string]$Directory) {
    $pending = [Collections.Generic.Stack[string]]::new()
    $pending.Push($Directory)
    while ($pending.Count -gt 0) {
        $current = $pending.Pop()
        $attributes = [IO.File]::GetAttributes($current)
        if (($attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
            throw 'Refusing traversal or cleanup of a reparse point'
        }
        if (($attributes -band [IO.FileAttributes]::Directory) -ne 0) {
            foreach ($entry in (Get-ChildItem -LiteralPath $current -Force)) {
                $pending.Push($entry.FullName)
            }
        } else { $current }
    }
}

function Get-Sha256([string]$Path) {
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Get-StreamHash([IO.Stream]$Stream) {
    $algorithm = [Security.Cryptography.SHA256]::Create()
    try { return [BitConverter]::ToString($algorithm.ComputeHash($Stream)).Replace('-', '').ToLowerInvariant() }
    finally { $algorithm.Dispose() }
}

function Assert-OriginalInstaller {
    Assert-True ((Get-Sha256 $script:OriginalZip) -ceq $script:InstallerHash) 'Original installer ZIP matches its published SHA256'
    $archive = [IO.Compression.ZipFile]::OpenRead($script:OriginalZip)
    try {
        $expected = @{}
        foreach ($entry in $archive.Entries) {
            $name = [string]$entry.FullName
            Assert-True ($name -cmatch '^[A-Za-z0-9._/-]+$' -and -not $name.StartsWith('/') -and
                -not ($name.Split('/') -contains '..') -and -not ($name.Split('/') -contains '.')) 'Original tool member path is safe'
            if ($name.EndsWith('/')) { continue }
            Assert-True (-not $expected.ContainsKey($name)) 'Original tool member is unique'
            $stream = $entry.Open()
            try { $expected[$name] = Get-StreamHash $stream }
            finally { $stream.Dispose() }
        }
        Assert-True ($expected.Count -eq 7 -and $expected.ContainsKey('tools/user-install/HarborDock-UserInstall.ps1') -and
            $expected.ContainsKey('tools/verify-portable.ps1')) 'Original installer has all seven published files'
        $actual = @(Get-PlainFiles $script:OriginalRoot)
        Assert-True ($actual.Count -eq $expected.Count) 'Extracted installer file count matches the original ZIP'
        foreach ($file in $actual) {
            $relative = $file.Substring($script:OriginalRoot.Length + 1).Replace('\', '/')
            Assert-True ($expected.ContainsKey($relative)) 'Extracted installer has no extra files'
            Assert-True ((Get-Sha256 $file) -ceq $expected[$relative]) 'Extracted tool file is byte-identical to the original ZIP'
        }
    } finally { $archive.Dispose() }
}

function Assert-Inputs {
    Assert-OriginalInstaller
    Assert-True ((Get-Sha256 $script:SumsPath) -ceq $script:SumsHash) 'Release .22 checksums match the fixed public commit bytes'
    $utf8 = [Text.UTF8Encoding]::new($false, $true)
    $sums = $utf8.GetString([IO.File]::ReadAllBytes($script:SumsPath))
    $expectedLine = $script:Packages[1].ZipSHA256 + '  ' + $script:Packages[1].Name
    Assert-True (@($sums -split '\r?\n' | Where-Object { $_ -ceq $expectedLine }).Count -eq 1) 'Fixed checksums name and authenticate the .22 portable ZIP'
    foreach ($package in $script:Packages) {
        Assert-True ((Split-Path -Leaf $package.Path) -ceq $package.Name) 'Portable ZIP has the expected release name'
        Assert-True ((Get-Sha256 $package.Path) -ceq $package.ZipSHA256) 'Portable ZIP matches the pinned published SHA256'
        $archive = [IO.Compression.ZipFile]::OpenRead($package.Path)
        try {
            $executables = @($archive.Entries | Where-Object { $_.FullName -ceq 'HarborDock.exe' })
            Assert-True ($executables.Count -eq 1) 'Portable ZIP contains one root executable'
            $stream = $executables[0].Open()
            try { $binaryHash = Get-StreamHash $stream } finally { $stream.Dispose() }
            Assert-True ($binaryHash -ceq $package.ExeSHA256) 'Archived EXE matches the pinned published SHA256'
            $records = @($archive.Entries | Where-Object { $_.FullName -ceq 'docs/verification.json' })
            Assert-True ($records.Count -eq 1) 'Portable ZIP contains one verification record'
            $reader = [IO.StreamReader]::new($records[0].Open(), $utf8)
            try { $record = $reader.ReadToEnd() | ConvertFrom-Json -ErrorAction Stop }
            finally { $reader.Dispose() }
            Assert-True ($record.version -ceq ('HarborDesk Dock ' + $package.Version) -and
                $record.binary_sha256 -ceq $package.ExeSHA256) 'Portable verification version and executable hash agree'
        } finally { $archive.Dispose() }
    }
}

function Assert-Sentinels {
    foreach ($sentinel in $script:Sentinels) {
        Assert-True (Test-Path -LiteralPath $sentinel.Path -PathType Leaf) 'Isolated application configuration sentinel survives'
        Assert-True ((Get-Sha256 $sentinel.Path) -ceq $sentinel.SHA256) 'Configuration sentinel bytes are unchanged'
        Assert-True ((Get-Item -LiteralPath $sentinel.Path).LastWriteTimeUtc.Ticks -eq $sentinel.Modified) 'Configuration sentinel modification time is unchanged'
        Assert-True (@(Get-PlainFiles (Split-Path -Parent $sentinel.Path)).Count -eq 1) 'Version-only launch creates no extra application configuration'
    }
}

function Invoke-Installer([string[]]$Arguments) {
    Assert-True ((Get-FullPath $script:Local).StartsWith($script:TempRoot + '\', [StringComparison]::OrdinalIgnoreCase)) 'Installer LOCALAPPDATA is inside this invocation temp directory'
    $all = @('-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', $script:Installer) + $Arguments
    foreach ($argument in $all) {
        if ($argument -match '["\r\n]' -or $argument.EndsWith('\')) { throw 'Unsupported child command argument' }
    }
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = $script:PowerShellExe
    $info.Arguments = ($all | ForEach-Object { '"' + $_ + '"' }) -join ' '
    $info.WorkingDirectory = $script:Working
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.EnvironmentVariables['LOCALAPPDATA'] = $script:Local
    $info.EnvironmentVariables['APPDATA'] = $script:Roaming
    $info.EnvironmentVariables['TEMP'] = $script:ChildTemp
    $info.EnvironmentVariables['TMP'] = $script:ChildTemp
    $info.EnvironmentVariables['PSModulePath'] = Join-Path $PSHOME 'Modules'
    $process = [Diagnostics.Process]::new()
    $process.StartInfo = $info
    try {
        Assert-True ($process.Start()) 'Installer process starts in the selected PowerShell host'
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit(90000)) {
            $process.Kill()
            $null = $process.WaitForExit(5000)
            throw 'Installer command timed out'
        }
        Assert-True ($stdout.Wait(5000) -and $stderr.Wait(5000)) 'Installer output streams finish'
        Assert-True ($process.ExitCode -eq 0) 'Installer command exits successfully'
        Assert-True ([string]::IsNullOrWhiteSpace($stderr.Result)) 'Successful installer command has no stderr'
        $result = $stdout.Result.Trim() | ConvertFrom-Json -ErrorAction Stop
        Assert-True ($result -is [pscustomobject] -and $result.Action -ceq $Arguments[0]) 'Installer returns a single JSON object for the requested action'
        $script:Commands++
        Assert-Sentinels
        return $result
    } finally { $process.Dispose() }
}

function Assert-State($Response, [string]$Active, [string[]]$Installed) {
    Assert-True ($Response.ActiveVersion -ceq $Active) 'Active version matches the current stage'
    $actual = @($Response.InstalledVersions | Sort-Object)
    $expected = @($Installed | Sort-Object)
    Assert-True (($actual -join '|') -ceq ($expected -join '|')) 'All installed versions match the expected side-by-side set'
}

function Complete-VersionStage([string]$Name, [string]$Action, $Response, [string]$Active, [string[]]$Installed) {
    Assert-State $Response $Active $Installed
    $status = Invoke-Installer @('Status')
    Assert-State $status $Active $Installed
    $hashes = [ordered]@{}
    foreach ($version in $Installed) {
        $package = @($script:Packages | Where-Object { $_.Version -ceq $version })[0]
        $executable = Join-Path $script:InstallRoot ('versions\' + $version + '\HarborDock.exe')
        Assert-True (Test-Path -LiteralPath $executable -PathType Leaf) 'Installed version executable exists'
        $hash = Get-Sha256 $executable
        Assert-True ($hash -ceq $package.ExeSHA256) 'Installed EXE stays byte-identical through upgrade and rollback'
        $hashes[$version] = $hash
    }
    $versionsDirectory = Join-Path $script:InstallRoot 'versions'
    $actualDirectories = @(Get-ChildItem -LiteralPath $versionsDirectory -Force | Select-Object -ExpandProperty Name | Sort-Object)
    Assert-True (($actualDirectories -join '|') -ceq (@($Installed | Sort-Object) -join '|')) 'No staging or unexpected version directories remain'
    $launch = Invoke-Installer @('Launch', '-VersionOnly')
    Assert-True ($launch.ActiveVersion -ceq $Active -and $launch.Version -ceq ('HarborDesk Dock ' + $Active)) 'Actual installed EXE reports its expected version through Launch -VersionOnly'
    $script:Stages.Add([pscustomobject][ordered]@{
        stage = $Name
        action = $Action
        active_version = $status.ActiveVersion
        installed_versions = @($status.InstalledVersions)
        installed_exe_sha256 = $hashes
        launch_version_only = $launch.Version
        configuration_sentinels_byte_identical = $true
        configuration_sentinels_mtime_unchanged = $true
    })
}

function Remove-InvocationTemp([string]$Directory, [string]$Parent, [string]$Guid) {
    $absolute = Get-FullPath $Directory
    $expected = Get-FullPath (Join-Path $Parent ('harbordock-upgrade-pair-' + $Guid))
    Assert-True ($Guid -cmatch '^[a-f0-9]{32}$' -and $absolute -ceq $expected -and
        [IO.Path]::GetDirectoryName($absolute) -ceq $Parent -and
        (Split-Path -Leaf $absolute) -ceq ('harbordock-upgrade-pair-' + $Guid)) 'Cleanup target is this GUID directory directly under system temp'
    Assert-PlainPath $absolute
    $null = @(Get-PlainFiles $absolute)
    Remove-Item -LiteralPath $absolute -Recurse -Force
    Assert-True (-not (Test-Path -LiteralPath $absolute)) 'Invocation temporary directory was safely removed'
}

$temp = $null
$createdTemp = $false
$failure = $null
$receipt = $null
$started = [DateTime]::UtcNow
$timer = [Diagnostics.Stopwatch]::StartNew()
$parentEnvironment = @{}
foreach ($name in @('LOCALAPPDATA', 'APPDATA', 'TEMP', 'TMP')) {
    $parentEnvironment[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
}
try {
    Assert-True ([Environment]::OSVersion.Platform -eq [PlatformID]::Win32NT) 'The test host is Windows'
    Add-Type -AssemblyName System.IO.Compression
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $script:OriginalZip = (Resolve-Path -LiteralPath $InstallerZip).ProviderPath
    $script:OriginalRoot = Get-FullPath ((Resolve-Path -LiteralPath $InstallerRoot).ProviderPath)
    $script:SumsPath = (Resolve-Path -LiteralPath $Release22Sums).ProviderPath
    foreach ($package in $script:Packages) { $package.Path = (Resolve-Path -LiteralPath $package.Path).ProviderPath }
    foreach ($path in @($script:OriginalZip, $script:OriginalRoot, $script:SumsPath, $script:Packages[0].Path, $script:Packages[1].Path)) {
        Assert-PlainPath $path
    }
    Assert-Inputs
    $script:Installer = Join-Path $script:OriginalRoot 'tools\user-install\HarborDock-UserInstall.ps1'
    $tempParent = Get-FullPath ([IO.Path]::GetTempPath())
    Assert-PlainPath $tempParent
    $tempGuid = [guid]::NewGuid().ToString('N')
    $temp = Join-Path $tempParent ('harbordock-upgrade-pair-' + $tempGuid)
    Assert-True (-not (Test-Path -LiteralPath $temp)) 'Invocation GUID directory does not already exist'
    [void](New-Item -ItemType Directory -Path $temp)
    $createdTemp = $true
    $script:TempRoot = Get-FullPath $temp
    $script:Local = Join-Path $temp 'Local'
    $script:Roaming = Join-Path $temp 'Roaming'
    $script:ChildTemp = Join-Path $temp 'Temp'
    $script:Working = Join-Path $temp 'Working'
    foreach ($directory in @($script:Local, $script:Roaming, $script:ChildTemp, $script:Working)) {
        [void][IO.Directory]::CreateDirectory($directory)
    }
    Assert-True ((Get-FullPath $script:Local) -ine (Get-FullPath $env:LOCALAPPDATA)) 'Isolated install directory differs from the caller default'
    $script:InstallRoot = Join-Path $script:Local 'Programs\HarborDock'
    $script:Sentinels = @()
    foreach ($base in @($script:Local, $script:Roaming)) {
        $config = Join-Path $base 'HarborDesk'
        [void][IO.Directory]::CreateDirectory($config)
        $sentinel = Join-Path $config 'upgrade-pair-sentinel.json'
        [IO.File]::WriteAllText($sentinel, ('{"schema":71,"preserve":"' + $tempGuid + '"}'), [Text.UTF8Encoding]::new($false))
        $script:Sentinels += [pscustomobject]@{
            Path = $sentinel
            SHA256 = Get-Sha256 $sentinel
            Modified = (Get-Item -LiteralPath $sentinel).LastWriteTimeUtc.Ticks
        }
    }

    $script:Phase = 'empty-profile'
    Assert-State (Invoke-Installer @('Status')) '' @()
    Assert-True (-not (Test-Path -LiteralPath $script:InstallRoot)) 'Empty status creates no install tree'

    $script:Phase = 'install-21'
    $response = Invoke-Installer @('Install', '-ZipPath', $script:Packages[0].Path, '-ExpectedSHA256', $script:Packages[0].ZipSHA256)
    Complete-VersionStage $script:Phase 'Install' $response '0.6.0-preview.21' @('0.6.0-preview.21')

    $script:Phase = 'upgrade-22'
    $response = Invoke-Installer @('Upgrade', '-ZipPath', $script:Packages[1].Path, '-ExpectedSHA256', $script:Packages[1].ZipSHA256)
    Complete-VersionStage $script:Phase 'Upgrade' $response '0.6.0-preview.22' @('0.6.0-preview.21', '0.6.0-preview.22')

    $script:Phase = 'rollback-21'
    $response = Invoke-Installer @('Rollback')
    Complete-VersionStage $script:Phase 'Rollback' $response '0.6.0-preview.21' @('0.6.0-preview.21', '0.6.0-preview.22')

    $script:Phase = 'return-22'
    $response = Invoke-Installer @('Rollback')
    Complete-VersionStage $script:Phase 'Rollback' $response '0.6.0-preview.22' @('0.6.0-preview.21', '0.6.0-preview.22')

    $script:Phase = 'uninstall'
    $removed = Invoke-Installer @('Uninstall')
    Assert-True ($removed.Removed -eq $true -and -not (Test-Path -LiteralPath $script:InstallRoot)) 'Uninstall removes the managed install tree'
    Assert-State (Invoke-Installer @('Status')) '' @()
    Assert-True (-not (Test-Path -LiteralPath $script:InstallRoot)) 'Post-uninstall status does not recreate the install tree'
    $script:Stages.Add([pscustomobject][ordered]@{
        stage = 'uninstall'
        action = 'Uninstall'
        removed = $removed.Removed
        install_tree_absent = $true
        status_empty = $true
        configuration_sentinels_byte_identical = $true
        configuration_sentinels_mtime_unchanged = $true
    })

    $script:Phase = 'final-input-verification'
    Assert-Inputs
    foreach ($name in $parentEnvironment.Keys) {
        Assert-True ([Environment]::GetEnvironmentVariable($name, 'Process') -ceq $parentEnvironment[$name]) 'Caller environment is unchanged'
    }
    $receipt = [ordered]@{
        schema_version = 1
        result = 'passed'
        started_utc = $started.ToString('o')
        host = [ordered]@{
            edition = $PSVersionTable.PSEdition
            powershell_version = $PSVersionTable.PSVersion.ToString()
            os_version = [Environment]::OSVersion.Version.ToString()
            process_architecture = $(if ([Environment]::Is64BitProcess) { 'x64' } else { 'x86' })
        }
        installer = [ordered]@{
            artifact = 'HarborDock-user-install-20.1.zip'
            sha256 = $script:InstallerHash
            extracted_files_byte_identical = 7
            inputs_unchanged_after_test = $true
        }
        release22_checksums = [ordered]@{
            commit = $script:Release22Commit
            url = 'https://raw.githubusercontent.com/gypg/HarborDesk/' + $script:Release22Commit + '/SHA256SUMS.txt'
            sha256 = $script:SumsHash
            matches_fixed_public_bytes = $true
        }
        packages = @($script:Packages | ForEach-Object {
            [ordered]@{ version = $_.Version; artifact = $_.Name; zip_sha256 = $_.ZipSHA256; exe_sha256 = $_.ExeSHA256 }
        })
        stages = @($script:Stages.ToArray())
        installer_commands = $script:Commands
        isolation = [ordered]@{
            temporary_localappdata = $true
            temporary_appdata = $true
            temporary_child_temp = $true
            temporary_working_directory = $true
            configuration_sentinel_count = 2
            caller_environment_unchanged = $true
            cleanup_completed = $false
        }
        windows11_install_acceptance = $false
    }
} catch {
    $failure = $_
} finally {
    if ($createdTemp) {
        try {
            Remove-InvocationTemp $temp $tempParent $tempGuid
            if ($null -ne $receipt) { $receipt.isolation.cleanup_completed = $true }
        } catch {
            if ($null -eq $failure) { $failure = $_; $script:Phase = 'temp-cleanup' }
            else { [Console]::Error.WriteLine('Temporary cleanup also failed; the test remains failed.') }
        }
    }
}

$timer.Stop()
if ($null -ne $failure) {
    $message = [string]$failure.Exception.Message
    $message = $message -replace '(?i)[a-z]:[\\/][^\r\n]*', '[local-path-redacted]'
    [Console]::Error.WriteLine(('ERROR during {0}: {1}' -f $script:Phase, $message))
    exit 1
}
$receipt['assertions'] = $script:Assertions
$receipt['elapsed_seconds'] = [Math]::Round($timer.Elapsed.TotalSeconds, 3)
$receipt | ConvertTo-Json -Depth 12 -Compress
