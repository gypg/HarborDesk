#requires -Version 5.1
[CmdletBinding()]
param(
    [Parameter(Mandatory, Position=0)]
    [ValidateSet('Install', 'Upgrade', 'Repair', 'Rollback', 'Uninstall', 'Launch', 'Status', 'SupportScope')]
    [string]$Action,

    [Parameter(Position=1)]
    [string]$ZipPath,

    [Parameter(Position=2)]
    [ValidatePattern('^[a-fA-F0-9]{64}$')]
    [string]$ExpectedSHA256,

    [string]$ExpectedActiveVersion,

    [string]$ExpectedNextVersion,

    [switch]$VersionOnly,

    [switch]$RegisterStartup,

    [switch]$RegisterProtocol,

    [string]$RegistryPrefix,

    [string]$SimulateArch,

    [int]$SimulateBuild = 0
)

Set-StrictMode -Version 3.0
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Security
Add-Type -AssemblyName System.IO.Compression
Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Text;

public static class HarborDockAtomicStateFile {
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern IntPtr FindWindow(string className, string title);
    [DllImport("user32.dll")]
    private static extern uint GetWindowThreadProcessId(IntPtr window, out uint processId);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern bool PostMessage(IntPtr window, uint message, IntPtr wParam, IntPtr lParam);

    public static bool RequestDockExit(uint pid) {
        IntPtr dock = FindWindow("HarborDesk.IndependentDock.Interactive", null);
        uint owner;
        return dock != IntPtr.Zero && GetWindowThreadProcessId(dock, out owner) != 0 &&
            owner == pid && PostMessage(dock, 0x0010, IntPtr.Zero, IntPtr.Zero);
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true, EntryPoint = "MoveFileExW")]
    private static extern bool MoveFileExW(string existingName, string newName, int flags);

    [StructLayout(LayoutKind.Sequential)]
    private struct SYSTEM_INFO {
        public ushort wProcessorArchitecture;
        public ushort wReserved;
        public uint dwPageSize;
        public IntPtr lpMinimumApplicationAddress;
        public IntPtr lpMaximumApplicationAddress;
        public UIntPtr dwActiveProcessorMask;
        public uint dwNumberOfProcessors;
        public uint dwProcessorType;
        public uint dwAllocationGranularity;
        public ushort wProcessorLevel;
        public ushort wProcessorRevision;
    }

    [DllImport("kernel32.dll", SetLastError = false)]
    private static extern void GetNativeSystemInfo(out SYSTEM_INFO lpSystemInfo);

    public static void Replace(string existingName, string newName) {
        const int MOVEFILE_REPLACE_EXISTING = 0x1;
        const int MOVEFILE_WRITE_THROUGH = 0x8;
        if (!MoveFileExW(existingName, newName, MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH))
            throw new Win32Exception(Marshal.GetLastWin32Error());
    }

    public static string GetNativeArchitecture() {
        SYSTEM_INFO info;
        GetNativeSystemInfo(out info);
        switch (info.wProcessorArchitecture) {
            case 9: return "x86_64";
            case 12: return "arm64";
            case 0: return "x86";
            default: return "unknown(" + info.wProcessorArchitecture + ")";
        }
    }
}
'@
$script:SchemaVersionV1 = 1
$script:SchemaVersionV2 = 2
$script:Entropy = [Text.Encoding]::UTF8.GetBytes('HarborDock.UserInstall.state.v1')
$script:VersionPattern = '^\d+\.\d+\.\d+(?:-preview\.\d+)?$'
$script:MinWindowsBuild = 19041
$script:StartupValueName = 'HarborDesk'
$script:ProtocolScheme = 'harbordock'
$script:QaRegistryPrefixPattern = '^Software\\HarborDock\.InstallQA-[A-Za-z0-9_-]{4,64}$'

function Get-Sha256([string]$Path) {
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Get-PathAttributes([string]$Path) {
    try { return [IO.File]::GetAttributes($Path) }
    catch [IO.FileNotFoundException] { return $null }
    catch [IO.DirectoryNotFoundException] { return $null }
}

function Assert-NotReparsePoint([string]$Path, [string]$Description) {
    # GetAttributes also sees dangling junctions, unlike Test-Path on some hosts.
    $current = [IO.Path]::GetFullPath($Path)
    while ($current) {
        $attributes = Get-PathAttributes $current
        if ($null -ne $attributes -and ($attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
            throw "$Description is a reparse point or has a reparse-point ancestor"
        }
        $current = [IO.Path]::GetDirectoryName($current)
    }
}

function Assert-DirectoryOrMissing([string]$Path, [string]$Description) {
    Assert-NotReparsePoint $Path $Description
    if ((Test-Path -LiteralPath $Path) -and -not (Get-Item -LiteralPath $Path -Force).PSIsContainer) {
        throw "$Description is not a directory"
    }
}

function Normalize-Arch([string]$Raw) {
    if ([string]::IsNullOrWhiteSpace($Raw)) { return 'unknown' }
    switch ($Raw.Trim().ToLowerInvariant()) {
        'x86_64' { return 'x86_64' }
        'amd64'  { return 'x86_64' }
        'x64'    { return 'x86_64' }
        'arm64'  { return 'arm64' }
        'aarch64' { return 'arm64' }
        'x86'    { return 'x86' }
        'i386'   { return 'x86' }
        'i686'   { return 'x86' }
        'intel'  { return 'x86' }
        default  { return $Raw.Trim().ToLowerInvariant() }
    }
}

function Get-SupportScope([string]$OverrideArch, [int]$OverrideBuild) {
    $isWindowsHost = ([Environment]::OSVersion.Platform -eq [PlatformID]::Win32NT)
    $detectedArch = if (-not [string]::IsNullOrWhiteSpace($OverrideArch)) {
        Normalize-Arch $OverrideArch
    } elseif ($isWindowsHost) {
        [HarborDockAtomicStateFile]::GetNativeArchitecture()
    } else {
        'unknown'
    }

    $productName = ''
    $displayVersion = ''
    $osBuild = 0
    $osUbr = $null
    if ($isWindowsHost) {
        $cvKey = $null
        try {
            $cvKey = [Microsoft.Win32.RegistryKey]::OpenBaseKey(
                [Microsoft.Win32.RegistryHive]::LocalMachine,
                [Microsoft.Win32.RegistryView]::Registry64
            ).OpenSubKey('SOFTWARE\Microsoft\Windows NT\CurrentVersion', $false)
            if ($null -ne $cvKey) {
                $buildText = [string]$cvKey.GetValue('CurrentBuildNumber', '')
                if ([string]::IsNullOrWhiteSpace($buildText)) { $buildText = [string]$cvKey.GetValue('CurrentBuild', '') }
                [void][int]::TryParse($buildText.Trim(), [ref]$osBuild)
                $ubrVal = $cvKey.GetValue('UBR', $null)
                if ($null -ne $ubrVal) { $osUbr = [int]$ubrVal }
                $productName = [string]$cvKey.GetValue('ProductName', '')
                $displayVersion = [string]$cvKey.GetValue('DisplayVersion', '')
                if ([string]::IsNullOrWhiteSpace($displayVersion)) {
                    $displayVersion = [string]$cvKey.GetValue('ReleaseId', '')
                }
            }
        } finally {
            if ($null -ne $cvKey) { $cvKey.Dispose() }
        }
    }
    if ($OverrideBuild -gt 0) {
        $osBuild = $OverrideBuild
    }

    $reasons = [Collections.Generic.List[string]]::new()
    if (-not $isWindowsHost) {
        $reasons.Add('The per-user installer requires Windows x64')
    }
    switch ($detectedArch) {
        'x86_64' { }
        'arm64'  { $reasons.Add('Windows ARM64 is not supported in this release (Windows x64 PE32+ only)') }
        'x86'    { $reasons.Add('32-bit Windows x86 is not supported in this release (Windows x64 PE32+ only)') }
        default  { $reasons.Add("CPU architecture '$detectedArch' is not supported (Windows x64 PE32+ only)") }
    }
    if ($osBuild -lt $script:MinWindowsBuild) {
        $reasons.Add("Windows build $osBuild is below the minimum supported Windows 10 2004 build $($script:MinWindowsBuild)")
    }

    return [pscustomobject]@{
        Action = 'SupportScope'
        Supported = ($reasons.Count -eq 0)
        TargetArchitecture = 'x86_64'
        TargetBinaryFormat = 'Windows x64 PE32+ (static CRT)'
        MinWindowsBuild = $script:MinWindowsBuild
        DetectedArchitecture = $detectedArch
        DetectedOsBuild = $osBuild
        DetectedOsUbr = $osUbr
        DetectedProductName = $productName
        DetectedDisplayVersion = $displayVersion
        DetectedWindowsGeneration = $(if ($osBuild -ge 22000) { 'Windows 11' } elseif ($osBuild -ge 10240) { 'Windows 10' } else { 'unknown' })
        UnsupportedReasons = @($reasons.ToArray())
        UnsupportedTargets = @('arm64', 'x86', 'windows-lt-19041', 'macos', 'linux')
        RuntimeDependencies = [pscustomobject]@{
            RequiresWebView2 = $false
            FullUiRequiresWebView2 = $true
            RequiresDotNet = $false
            RequiresVcRedist = $false
            RequiresAdmin = $false
            ExternalRuntimes = @()
            BuiltinWindowsApis = @('Win32', 'Direct3D 11', 'Direct2D', 'DirectWrite', 'DXGI', 'DWM', 'WASAPI', 'WinHTTP', 'DPAPI', 'Shell32', 'ComCtl32')
        }
        InstallContract = [pscustomobject]@{
            InstallRoot = '%LOCALAPPDATA%\Programs\HarborDock'
            UserDataPreserved = @('%LOCALAPPDATA%\HarborDesk', '%APPDATA%\HarborDesk')
            StartupRegistryKey = 'HKCU\Software\Microsoft\Windows\CurrentVersion\Run'
            StartupRegistryValue = $script:StartupValueName
            CallbackProtocolScheme = $script:ProtocolScheme
            CallbackProtocolKey = 'HKCU\Software\Classes\' + $script:ProtocolScheme
            CallbackCommandTemplate = '"<active-HarborDock.exe>" --login-callback "%1"'
        }
    }
}

function Assert-SupportedPlatform([string]$OverrideArch, [int]$OverrideBuild) {
    $scope = Get-SupportScope $OverrideArch $OverrideBuild
    if (-not $scope.Supported) {
        throw ('Unsupported platform: ' + ($scope.UnsupportedReasons -join '; '))
    }
    return $scope
}

function Get-RegistryScope([string]$Prefix) {
    if ([string]::IsNullOrWhiteSpace($Prefix)) {
        return [pscustomobject]@{
            IsIsolated = $false
            Prefix = ''
            RunSubKey = 'Software\Microsoft\Windows\CurrentVersion\Run'
            ProtocolSubKey = 'Software\Classes\' + $script:ProtocolScheme
        }
    }
    $clean = $Prefix.Trim().Trim('\')
    if ($clean -cnotmatch $script:QaRegistryPrefixPattern) {
        throw "RegistryPrefix must match 'Software\HarborDock.InstallQA-<id>' for isolated QA"
    }
    return [pscustomobject]@{
        IsIsolated = $true
        Prefix = $clean
        RunSubKey = $clean + '\Run'
        ProtocolSubKey = $clean + '\Classes\' + $script:ProtocolScheme
    }
}

function Get-InstallLocations {
    if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) {
        throw 'The per-user installer requires Windows'
    }
    if ([string]::IsNullOrWhiteSpace($env:LOCALAPPDATA) -or $env:LOCALAPPDATA -notmatch '^[A-Za-z]:[\\/]') {
        throw 'LOCALAPPDATA must be an absolute local-drive per-user path'
    }
    $local = [IO.Path]::GetFullPath($env:LOCALAPPDATA).TrimEnd('\')
    if ($local.Length -le 3 -or $local.Substring(2) -match ':') { throw 'LOCALAPPDATA is not a per-user directory' }
    Assert-NotReparsePoint $local 'LOCALAPPDATA'
    if (-not (Test-Path -LiteralPath $local -PathType Container)) {
        throw 'LOCALAPPDATA directory does not exist'
    }
    $programs = Join-Path $local 'Programs'
    $root = Join-Path $programs 'HarborDock'
    Assert-DirectoryOrMissing $programs 'Programs directory'
    Assert-DirectoryOrMissing $root 'HarborDock install directory'
    return [pscustomobject]@{
        Local = $local
        Programs = $programs
        Root = $root
        Versions = Join-Path $root 'versions'
        State = Join-Path $root 'state.bin'
    }
}

function Get-PathDigest([string]$Path) {
    $bytes = [Text.Encoding]::UTF8.GetBytes($Path.ToUpperInvariant())
    $algorithm = [Security.Cryptography.SHA256]::Create()
    try { return [BitConverter]::ToString($algorithm.ComputeHash($bytes)).Replace('-', '').ToLowerInvariant() }
    finally { $algorithm.Dispose() }
}

function Enter-InstallMutex([string]$LocalPath) {
    $name = 'Local\HarborDock.UserInstall.' + (Get-PathDigest $LocalPath).Substring(0, 24)
    $mutex = [Threading.Mutex]::new($false, $name)
    $acquired = $false
    try { $acquired = $mutex.WaitOne(0) }
    catch [Threading.AbandonedMutexException] { $acquired = $true }
    if (-not $acquired) {
        $mutex.Dispose()
        throw 'Another HarborDock install operation is in progress for this user'
    }
    return $mutex
}

function Protect-State($State) {
    $json = ConvertTo-Json -InputObject $State -Depth 20 -Compress
    $plain = [Text.Encoding]::UTF8.GetBytes($json)
    return [Security.Cryptography.ProtectedData]::Protect(
        $plain,
        $script:Entropy,
        [Security.Cryptography.DataProtectionScope]::CurrentUser
    )
}

function Assert-Fields($Object, [string[]]$Names, [string]$Description) {
    if ($null -eq $Object -or $Object -isnot [pscustomobject]) { throw "$Description is not an object" }
    $actual = @($Object.PSObject.Properties.Name)
    if ($actual.Count -ne $Names.Count) { throw "$Description has unknown or missing fields" }
    foreach ($name in $Names) {
        if ($actual -cnotcontains $name) { throw "$Description has unknown or missing fields" }
    }
}

function New-EmptyIntegrations {
    return [pscustomobject]@{
        RegistryPrefix = ''
        StartupOwned = $false
        StartupCommand = ''
        ProtocolOwned = $false
        ProtocolCommand = ''
    }
}

function Get-StateIntegrations($State) {
    if ($null -ne $State -and ($State.PSObject.Properties.Name -ccontains 'Integrations') -and $null -ne $State.Integrations) {
        return $State.Integrations
    }
    return New-EmptyIntegrations
}

function Set-StateIntegrations($State, $Integrations) {
    $hasIntegrations = ($State.PSObject.Properties.Name -ccontains 'Integrations')
    if ($Integrations.StartupOwned -or $Integrations.ProtocolOwned) {
        $State.Schema = $script:SchemaVersionV2
        if ($hasIntegrations) {
            $State.Integrations = $Integrations
        } else {
            $State | Add-Member -NotePropertyName 'Integrations' -NotePropertyValue $Integrations -Force
        }
    } elseif ($hasIntegrations) {
        $State.Integrations = $Integrations
    }
}

function Read-State([string]$StatePath) {
    Assert-NotReparsePoint $StatePath 'Install state'
    if (-not (Test-Path -LiteralPath $StatePath -PathType Leaf)) {
        throw 'Install directory has no valid HarborDock ownership state; refusing takeover'
    }
    $file = Get-Item -LiteralPath $StatePath -Force
    if ($file.Length -lt 32 -or $file.Length -gt 4MB) {
        throw 'Install ownership state has an invalid size'
    }
    try {
        $protected = [IO.File]::ReadAllBytes($StatePath)
        $plain = [Security.Cryptography.ProtectedData]::Unprotect(
            $protected,
            $script:Entropy,
            [Security.Cryptography.DataProtectionScope]::CurrentUser
        )
        $json = [Text.UTF8Encoding]::new($false, $true).GetString($plain)
        $state = ConvertFrom-Json -InputObject $json -ErrorAction Stop
    } catch {
        throw 'Install ownership state is corrupt or belongs to another user'
    }
    if ($null -eq $state -or $state -isnot [pscustomobject]) {
        throw 'Install ownership state is not an object'
    }
    $schema = if ($state.PSObject.Properties.Name -ccontains 'Schema') { $state.Schema } else { $null }
    if (($schema -isnot [int] -and $schema -isnot [long]) -or ($schema -ne $script:SchemaVersionV1 -and $schema -ne $script:SchemaVersionV2)) {
        throw 'Install ownership state has an unsupported schema'
    }
    if ($schema -eq $script:SchemaVersionV1) {
        Assert-Fields $state @('Schema', 'InstallId', 'RootDigest', 'ActiveVersion', 'Versions', 'History') 'Install ownership state'
    } else {
        Assert-Fields $state @('Schema', 'InstallId', 'RootDigest', 'ActiveVersion', 'Versions', 'History', 'Integrations') 'Install ownership state'
        Assert-Fields $state.Integrations @('RegistryPrefix', 'StartupOwned', 'StartupCommand', 'ProtocolOwned', 'ProtocolCommand') 'Install integrations state'
        if ($state.Integrations.RegistryPrefix -isnot [string] -or
            $state.Integrations.StartupOwned -isnot [bool] -or
            $state.Integrations.StartupCommand -isnot [string] -or
            $state.Integrations.ProtocolOwned -isnot [bool] -or
            $state.Integrations.ProtocolCommand -isnot [string]) {
            throw 'Install integrations state has invalid field types'
        }
        if ($state.Integrations.RegistryPrefix -and $state.Integrations.RegistryPrefix -cnotmatch $script:QaRegistryPrefixPattern) {
            throw 'Install integrations state has an invalid RegistryPrefix'
        }
    }
    $installId = [guid]::Empty
    if (-not [guid]::TryParse([string]$state.InstallId, [ref]$installId) -or $installId -eq [guid]::Empty) {
        throw 'Install ownership state has an unsupported schema'
    }
    if ($state.Versions -isnot [array] -or $state.History -isnot [array] -or @($state.History).Count -gt 50 -or
        $state.ActiveVersion -isnot [string]) {
        throw 'Install ownership state is incomplete'
    }
    if ($state.RootDigest -cne (Get-PathDigest (Split-Path -Parent $StatePath))) {
        throw 'Install ownership state belongs to a different install directory'
    }
    return $state
}

function Write-State([string]$StatePath, $State) {
    $parent = Split-Path -Parent $StatePath
    Assert-NotReparsePoint $parent 'Install directory'
    Assert-NotReparsePoint $StatePath 'Install state'
    $temp = $StatePath + '.tmp-' + [guid]::NewGuid().ToString('N')
    $bytes = Protect-State $State
    $stream = $null
    try {
        $stream = [IO.File]::Open($temp, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
        $stream.Write($bytes, 0, $bytes.Length)
        $stream.Flush($true)
        $stream.Dispose()
        $stream = $null
        if (Test-Path -LiteralPath $StatePath) {
            [HarborDockAtomicStateFile]::Replace($temp, $StatePath)
        } else {
            [IO.File]::Move($temp, $StatePath)
        }
    } finally {
        if ($null -ne $stream) { $stream.Dispose() }
        if (Test-Path -LiteralPath $temp) { [IO.File]::Delete($temp) }
    }
}

function Get-TreeSnapshot([string]$Directory) {
    Assert-NotReparsePoint $Directory 'Installed version directory'
    if (-not (Test-Path -LiteralPath $Directory -PathType Container)) {
        throw 'An installed version directory is missing'
    }
    $base = [IO.Path]::GetFullPath($Directory).TrimEnd('\')
    $pending = [Collections.Generic.Stack[string]]::new()
    $entries = [Collections.Generic.List[object]]::new()
    $names = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    $pending.Push($base)
    while ($pending.Count -gt 0) {
        $current = $pending.Pop()
        Assert-NotReparsePoint $current 'Installed directory'
        foreach ($item in (Get-ChildItem -LiteralPath $current -Force)) {
            Assert-NotReparsePoint $item.FullName 'Installed file or directory'
            $relative = $item.FullName.Substring($base.Length).TrimStart('\').Replace('\', '/')
            if ([string]::IsNullOrWhiteSpace($relative) -or -not $names.Add($relative)) {
                throw 'Installed tree contains an aliased path'
            }
            if ($item.PSIsContainer) {
                $entries.Add([pscustomobject]@{ Path = $relative; Kind = 'Directory'; SHA256 = '' })
                $pending.Push($item.FullName)
            } else {
                $entries.Add([pscustomobject]@{ Path = $relative; Kind = 'File'; SHA256 = (Get-Sha256 $item.FullName) })
            }
        }
    }
    return $entries.ToArray()
}

function Assert-VersionMatches($Record, [string]$Directory) {
    $actual = @(Get-TreeSnapshot $Directory)
    $expected = @($Record.Entries)
    if ($actual.Count -ne $expected.Count) { throw 'Installed version contents differ from the protected manifest' }
    $map = [Collections.Generic.Dictionary[string,object]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($entry in $actual) { $map.Add([string]$entry.Path, $entry) }
    foreach ($entry in $expected) {
        Assert-Fields $entry @('Path', 'Kind', 'SHA256') 'Installed manifest entry'
        $key = [string]$entry.Path
        if (-not $map.ContainsKey($key)) { throw 'Installed version contents differ from the protected manifest' }
        $seen = $map[$key]
        if ($seen.Kind -cne [string]$entry.Kind -or $seen.SHA256 -cne [string]$entry.SHA256) {
            throw 'Installed version contents differ from the protected manifest'
        }
        [void]$map.Remove($key)
    }
    if ($map.Count -ne 0) { throw 'Installed version manifest has duplicate paths' }
    $exe = @($expected | Where-Object { $_.Path -ceq 'HarborDock.exe' -and $_.Kind -ceq 'File' })
    if ($exe.Count -ne 1 -or $exe[0].SHA256 -cne $Record.ExeSHA256) {
        throw 'Installed EXE hash differs from the protected package hash'
    }
}

function Assert-OwnedRoot($Locations, [switch]$AllowDamagedVersion) {
    Assert-DirectoryOrMissing $Locations.Root 'HarborDock install directory'
    if (-not (Test-Path -LiteralPath $Locations.Root -PathType Container)) { return $null }
    if (-not (Test-Path -LiteralPath $Locations.State -PathType Leaf)) {
        throw 'Install directory has no valid HarborDock ownership state; refusing takeover'
    }
    $state = Read-State $Locations.State
    Assert-DirectoryOrMissing $Locations.Versions 'Installed versions directory'
    if (-not (Test-Path -LiteralPath $Locations.Versions -PathType Container)) {
        if (-not $AllowDamagedVersion) {
            throw 'Owned install is missing its versions directory'
        }
    }
    $rootNames = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($item in (Get-ChildItem -LiteralPath $Locations.Root -Force)) {
        Assert-NotReparsePoint $item.FullName 'Install entry'
        [void]$rootNames.Add($item.Name)
    }
    if ($AllowDamagedVersion) {
        foreach ($name in $rootNames) {
            if ($name -ine 'state.bin' -and $name -ine 'versions') {
                throw 'Install directory contains unowned or unexpected entries'
            }
        }
    } else {
        if ($rootNames.Count -ne 2 -or -not $rootNames.Contains('state.bin') -or -not $rootNames.Contains('versions')) {
            throw 'Install directory contains unowned or unexpected entries'
        }
    }

    $records = @($state.Versions)
    $seenVersions = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($record in $records) {
        Assert-Fields $record @('Version', 'ZipSHA256', 'ExeSHA256', 'Entries') 'Installed version record'
        $version = [string]$record.Version
        if ($version -notmatch $script:VersionPattern -or -not $seenVersions.Add($version)) {
            throw 'Install state contains an invalid or duplicate version'
        }
        if ($record.ZipSHA256 -cnotmatch '^[a-f0-9]{64}$' -or $record.ExeSHA256 -cnotmatch '^[a-f0-9]{64}$' -or
            $record.Entries -isnot [array] -or $record.Entries.Count -eq 0) {
            throw 'Install state contains invalid package hashes'
        }
        if (-not $AllowDamagedVersion) {
            $versionDir = Join-Path $Locations.Versions $version
            Assert-DirectoryOrMissing $versionDir 'Installed version directory'
            Assert-VersionMatches $record $versionDir
        }
    }
    if (Test-Path -LiteralPath $Locations.Versions -PathType Container) {
        $installedNames = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
        foreach ($item in (Get-ChildItem -LiteralPath $Locations.Versions -Force)) {
            Assert-NotReparsePoint $item.FullName 'Installed version entry'
            if (-not $item.PSIsContainer -or -not $seenVersions.Contains($item.Name)) {
                throw 'Versions directory contains an unowned entry'
            }
            [void]$installedNames.Add($item.Name)
        }
        if (-not $AllowDamagedVersion -and $installedNames.Count -ne $seenVersions.Count) {
            throw 'An owned version directory is missing'
        }
    }

    $active = [string]$state.ActiveVersion
    if (-not $active -or -not $seenVersions.Contains($active)) { throw 'Active version is not owned by this install' }
    foreach ($prior in @($state.History)) {
        if (-not $seenVersions.Contains([string]$prior)) { throw 'Install history references a missing version' }
    }
    return $state
}

function Get-VerifiedPackage([string]$PackagePath, [string]$ExpectedHash) {
    if ([string]::IsNullOrWhiteSpace($PackagePath) -or [string]::IsNullOrWhiteSpace($ExpectedHash)) {
        throw 'Install, Upgrade, and Repair require a portable ZIP and its expected SHA-256'
    }
    $zip = (Resolve-Path -LiteralPath $PackagePath).ProviderPath
    Assert-NotReparsePoint $zip 'Portable ZIP'
    $verifier = Join-Path (Split-Path -Parent $PSScriptRoot) 'verify-portable.ps1'
    if (-not (Test-Path -LiteralPath $verifier -PathType Leaf)) { throw 'Portable archive verifier is missing' }
    $result = @(& $verifier $zip $ExpectedHash)
    if ($result.Count -ne 1 -or $null -eq $result[0].Version -or $null -eq $result[0].ExeSHA256) {
        throw 'Portable archive verifier returned an invalid result'
    }
    $version = ([regex]::Match([string]$result[0].Version, '^HarborDesk Dock (.+)$')).Groups[1].Value
    if ($version -notmatch $script:VersionPattern) { throw 'Portable archive version is invalid' }
    if ([string]$result[0].ZipSHA256 -ine $ExpectedHash -or [string]$result[0].ExeSHA256 -notmatch '^[a-f0-9]{64}$') {
        throw 'Portable archive verifier returned inconsistent hashes'
    }
    return [pscustomobject]@{
        Path = $zip
        Version = $version
        ZipSHA256 = ([string]$result[0].ZipSHA256).ToLowerInvariant()
        ExeSHA256 = ([string]$result[0].ExeSHA256).ToLowerInvariant()
        Title = [string]$result[0].Version
    }
}

function Open-VerifiedArchive([string]$PackagePath, [string]$ExpectedHash) {
    $stream = [IO.File]::Open($PackagePath, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
    try {
        $algorithm = [Security.Cryptography.SHA256]::Create()
        try { $actualHash = [BitConverter]::ToString($algorithm.ComputeHash($stream)).Replace('-', '').ToLowerInvariant() }
        finally { $algorithm.Dispose() }
        if ($actualHash -cne $ExpectedHash.ToLowerInvariant()) { throw 'Portable ZIP changed after verification' }
        $stream.Position = 0
        $archive = [IO.Compression.ZipArchive]::new($stream, [IO.Compression.ZipArchiveMode]::Read, $true)
        return [pscustomobject]@{ Stream = $stream; Archive = $archive }
    } catch {
        $stream.Dispose()
        throw
    }
}

function Get-ValidatedZipEntries($Archive) {
    $names = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    $kinds = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::OrdinalIgnoreCase)
    $entries = [Collections.Generic.List[object]]::new()
    foreach ($entry in $Archive.Entries) {
        $path = [string]$entry.FullName
        $directory = $path.EndsWith('/')
        if ($directory) { $path = $path.Substring(0, $path.Length - 1) }
        if ([string]::IsNullOrWhiteSpace($path) -or -not $names.Add($path)) { throw 'Portable ZIP has duplicate or empty paths' }
        $parts = $path.Split([char]'/')
        $prefix = ''
        for ($index = 0; $index -lt $parts.Count; $index++) {
            $part = $parts[$index]
            if (-not $part -or $part -in @('.', '..') -or
                $part -match '[\\:\x00-\x1f<>"|?*]|[. ]$|^(CON|PRN|AUX|NUL|(?:COM|LPT)[0-9¹²³])(?:\.|$)') {
                throw 'Portable ZIP contains an unsafe path'
            }
            $prefix = if ($prefix) { "$prefix/$part" } else { $part }
            $kind = if (-not $directory -and $index -eq $parts.Count - 1) { 'file' } else { 'dir' }
            $canonical = "$kind $prefix"
            if ($kinds.ContainsKey($prefix) -and $kinds[$prefix] -cne $canonical) { throw 'Portable ZIP contains conflicting paths' }
            $kinds[$prefix] = $canonical
        }
        $type = ($entry.ExternalAttributes -shr 16) -band 0xf000
        if ($type -notin @(0, 0x8000, 0x4000) -or ($entry.ExternalAttributes -band 0x400)) {
            throw 'Portable ZIP contains a link or special file'
        }
        if ($directory) {
            if ($entry.Length -ne 0 -or $type -eq 0x8000) { throw 'Portable ZIP contains a malformed directory' }
        } elseif ($entry.Length -le 0 -or $type -eq 0x4000) {
            throw 'Portable ZIP contains a malformed file'
        }
        $entries.Add([pscustomobject]@{ Entry = $entry; Path = $path; Directory = $directory })
    }
    return $entries.ToArray()
}

function Expand-VerifiedPackage($Package, [string]$Stage) {
    $opened = Open-VerifiedArchive $Package.Path $Package.ZipSHA256
    try {
        $entries = @(Get-ValidatedZipEntries $opened.Archive)
        $stageFull = [IO.Path]::GetFullPath($Stage).TrimEnd('\')
        $prefix = $stageFull + '\'
        foreach ($entry in $entries) {
            $relative = $entry.Path.Replace('/', '\')
            $target = [IO.Path]::GetFullPath((Join-Path $stageFull $relative))
            if (-not $target.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
                throw 'Portable ZIP path escapes the staging directory'
            }
            if ($entry.Directory) {
                Assert-NotReparsePoint $target 'Staging directory'
                [void][IO.Directory]::CreateDirectory($target)
                continue
            }
            $parent = Split-Path -Parent $target
            Assert-NotReparsePoint $parent 'Staging directory'
            [void][IO.Directory]::CreateDirectory($parent)
            Assert-NotReparsePoint $target 'Staging file'
            $input = $entry.Entry.Open()
            $output = $null
            try {
                $output = [IO.File]::Open($target, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
                $input.CopyTo($output)
            } finally {
                $input.Dispose()
                if ($null -ne $output) { $output.Dispose() }
            }
        }
    } finally {
        $opened.Archive.Dispose()
        $opened.Stream.Dispose()
    }
}

function Get-ExecutableVersion([string]$Executable) {
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = $Executable
    $info.Arguments = '--version'
    $info.WorkingDirectory = Split-Path -Parent $Executable
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $process = [Diagnostics.Process]::new()
    $process.StartInfo = $info
    try {
        if (-not $process.Start()) { throw 'EXE did not start' }
        $stdoutTask = $process.StandardOutput.ReadToEndAsync()
        $stderrTask = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit(30000)) {
            $process.Kill()
            throw 'EXE version check timed out'
        }
        $null = $stdoutTask.Wait(5000)
        $null = $stderrTask.Wait(5000)
        if ($process.ExitCode -ne 0) { throw 'EXE version check failed' }
        return $stdoutTask.Result.Trim()
    } finally {
        $process.Dispose()
    }
}

function New-InitialState([string]$Root) {
    return [pscustomobject]@{
        Schema = $script:SchemaVersionV1
        InstallId = [guid]::NewGuid().ToString('D')
        RootDigest = Get-PathDigest $Root
        ActiveVersion = ''
        Versions = @()
        History = @()
    }
}

function Find-VersionRecord($State, [string]$Version) {
    foreach ($record in @($State.Versions)) {
        if ([string]$record.Version -ceq $Version) { return $record }
    }
    return $null
}

function Set-ActiveVersion($State, [string]$Version) {
    $old = [string]$State.ActiveVersion
    $history = [Collections.Generic.List[string]]::new()
    foreach ($prior in @($State.History)) { $history.Add([string]$prior) }
    if ($old -and $old -cne $Version) { $history.Add($old) }
    $State.History = @($history.ToArray() | Select-Object -Last 50)
    $State.ActiveVersion = $Version
}

function Remove-DirectorySafely([string]$Directory) {
    $root = (Get-InstallLocations).Root
    $resolved = [IO.Path]::GetFullPath($Directory).TrimEnd('\')
    if (-not $resolved.StartsWith($root + '\', [StringComparison]::OrdinalIgnoreCase)) {
        throw 'Removal target is outside the managed install directory'
    }
    Assert-NotReparsePoint $Directory 'Managed directory'
    foreach ($item in (Get-ChildItem -LiteralPath $Directory -Force)) {
        Assert-NotReparsePoint $item.FullName 'Managed entry'
        if ($item.PSIsContainer) {
            Remove-DirectorySafely $item.FullName
        } else {
            [IO.File]::Delete($item.FullName)
        }
    }
    [IO.Directory]::Delete($Directory, $false)
}

function Get-ActiveExecutablePath($Locations, $State) {
    return Join-Path (Join-Path $Locations.Versions ([string]$State.ActiveVersion)) 'HarborDock.exe'
}

function Format-StartupCommand([string]$ExePath) {
    $command = '"' + $ExePath + '"'
    $version = [IO.Path]::GetFileName([IO.Path]::GetDirectoryName($ExePath))
    if ($version -match '^\d+\.\d+\.\d+$' -and [version]$version -ge [version]'1.0.9' -and $command.Length -le 249) {
        return $command + ' --startup'
    }
    if ($command.Length -gt 259) { throw 'Startup command exceeds the Windows Run limit' }
    return $command
}

function Test-InstalledStartup($Locations, $State, [string]$Command) {
    if (-not $Command) { return $false }
    foreach ($record in $State.Versions) {
        $exe = Join-Path (Join-Path $Locations.Versions $record.Version) 'HarborDock.exe'
        if ($Command -ieq ('"' + $exe + '"') -or $Command -ieq ('"' + $exe + '" --startup')) {
            return $true
        }
    }
    return $false
}

function Format-ProtocolCommand([string]$ExePath) {
    return '"' + $ExePath + '" --login-callback "%1"'
}

function Test-CommandPointsInsideRoot([string]$Command, [string]$RootPath) {
    if ([string]::IsNullOrWhiteSpace($Command)) { return $false }
    $trimmed = $Command.Trim()
    $exePart = if ($trimmed.StartsWith('"')) {
        $endQuote = $trimmed.IndexOf('"', 1)
        if ($endQuote -le 1) { return $false }
        $trimmed.Substring(1, $endQuote - 1)
    } else {
        ($trimmed -split '\s+', 2)[0]
    }
    try {
        $fullExe = [IO.Path]::GetFullPath($exePart)
        $fullRoot = [IO.Path]::GetFullPath($RootPath).TrimEnd('\') + '\'
        return $fullExe.StartsWith($fullRoot, [StringComparison]::OrdinalIgnoreCase)
    } catch {
        return $false
    }
}

function Read-HkcuStringValue([string]$SubKey, [string]$ValueName) {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($SubKey, $false)
    if ($null -eq $key) { return $null }
    try {
        $val = $key.GetValue($ValueName, $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        if ($null -eq $val) { return $null }
        return [string]$val
    } finally {
        $key.Dispose()
    }
}

function Assert-StartupRegistrationAllowed($Locations, $RegScope, $Integrations, [bool]$WantRegister, [switch]$AllowRepairDrift) {
    $shouldManage = $WantRegister -or [bool]$Integrations.StartupOwned
    if (-not $shouldManage) { return $false }
    $existing = Read-HkcuStringValue $RegScope.RunSubKey $script:StartupValueName
    if ($null -ne $existing) {
        $ownedMatch = ([bool]$Integrations.StartupOwned -and ($existing -ieq $Integrations.StartupCommand))
        $insideRoot = Test-CommandPointsInsideRoot $existing $Locations.Root
        if (-not $ownedMatch -and -not $insideRoot) {
            if ($AllowRepairDrift -and [bool]$Integrations.StartupOwned) {
                throw 'Startup Run entry was modified to point outside this HarborDock install; refusing overwrite'
            }
            throw 'An existing foreign Run\HarborDesk startup entry points outside this HarborDock install; refusing overwrite'
        }
    }
    return $true
}

function Assert-ProtocolRegistrationAllowed($Locations, $RegScope, $Integrations, [bool]$WantRegister, [switch]$AllowRepairDrift) {
    $shouldManage = $WantRegister -or [bool]$Integrations.ProtocolOwned
    if (-not $shouldManage) { return $false }
    $cmdSubKey = $RegScope.ProtocolSubKey + '\shell\open\command'
    $existingCmd = Read-HkcuStringValue $cmdSubKey ''
    if ($null -ne $existingCmd) {
        $ownedMatch = ([bool]$Integrations.ProtocolOwned -and ($existingCmd -ieq $Integrations.ProtocolCommand))
        $insideRoot = Test-CommandPointsInsideRoot $existingCmd $Locations.Root
        if (-not $ownedMatch -and -not $insideRoot) {
            if ($AllowRepairDrift -and [bool]$Integrations.ProtocolOwned) {
                throw 'Protocol harbordock:// handler was modified to point outside this HarborDock install; refusing overwrite'
            }
            throw 'An existing foreign harbordock:// protocol handler points outside this HarborDock install; refusing overwrite'
        }
    }
    return $true
}

function Sync-StartupRegistration($Locations, $RegScope, $Integrations, [string]$ActiveExe, [bool]$WantRegister, [switch]$AllowRepairDrift) {
    if (-not (Assert-StartupRegistrationAllowed $Locations $RegScope $Integrations $WantRegister -AllowRepairDrift:$AllowRepairDrift)) {
        return 'unmanaged'
    }
    $desired = Format-StartupCommand $ActiveExe
    $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey($RegScope.RunSubKey, $true)
    try {
        $key.SetValue($script:StartupValueName, $desired, [Microsoft.Win32.RegistryValueKind]::String)
    } finally {
        $key.Dispose()
    }
    $Integrations.StartupOwned = $true
    $Integrations.StartupCommand = $desired
    return 'registered'
}

function Sync-ProtocolRegistration($Locations, $RegScope, $Integrations, [string]$ActiveExe, [bool]$WantRegister, [switch]$AllowRepairDrift) {
    if (-not (Assert-ProtocolRegistrationAllowed $Locations $RegScope $Integrations $WantRegister -AllowRepairDrift:$AllowRepairDrift)) {
        return 'unmanaged'
    }
    $desiredCmd = Format-ProtocolCommand $ActiveExe
    $cmdSubKey = $RegScope.ProtocolSubKey + '\shell\open\command'

    $rootKey = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey($RegScope.ProtocolSubKey, $true)
    try {
        $rootKey.SetValue('', 'URL:HarborDock Login Callback', [Microsoft.Win32.RegistryValueKind]::String)
        $rootKey.SetValue('URL Protocol', '', [Microsoft.Win32.RegistryValueKind]::String)
    } finally {
        $rootKey.Dispose()
    }
    $iconKey = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey($RegScope.ProtocolSubKey + '\DefaultIcon', $true)
    try {
        $iconKey.SetValue('', ($ActiveExe + ',0'), [Microsoft.Win32.RegistryValueKind]::String)
    } finally {
        $iconKey.Dispose()
    }
    $cmdKey = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey($cmdSubKey, $true)
    try {
        $cmdKey.SetValue('', $desiredCmd, [Microsoft.Win32.RegistryValueKind]::String)
    } finally {
        $cmdKey.Dispose()
    }
    $Integrations.ProtocolOwned = $true
    $Integrations.ProtocolCommand = $desiredCmd
    return 'registered'
}

function Remove-OwnedRegistrations($Locations, $State, $ExplicitRegScope) {
    $integrations = Get-StateIntegrations $State
    $effectivePrefix = if (-not [string]::IsNullOrWhiteSpace($integrations.RegistryPrefix)) {
        $integrations.RegistryPrefix
    } elseif ($null -ne $ExplicitRegScope) {
        $ExplicitRegScope.Prefix
    } else {
        ''
    }
    $regScope = Get-RegistryScope $effectivePrefix
    $startupStatus = 'unmanaged'
    $protocolStatus = 'unmanaged'

    if ([bool]$integrations.StartupOwned) {
        $existing = Read-HkcuStringValue $regScope.RunSubKey $script:StartupValueName
        if ($null -eq $existing) {
            $startupStatus = 'already-absent'
        } elseif ($existing -ieq $integrations.StartupCommand -or (Test-CommandPointsInsideRoot $existing $Locations.Root)) {
            $runKey = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($regScope.RunSubKey, $true)
            if ($null -ne $runKey) {
                try { $runKey.DeleteValue($script:StartupValueName, $false) }
                finally { $runKey.Dispose() }
            }
            $startupStatus = 'removed'
        } else {
            $startupStatus = 'preserved-foreign'
        }
    }

    if ([bool]$integrations.ProtocolOwned) {
        $cmdSubKey = $regScope.ProtocolSubKey + '\shell\open\command'
        $existingCmd = Read-HkcuStringValue $cmdSubKey ''
        if ($null -eq $existingCmd) {
            $protoCheck = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($regScope.ProtocolSubKey, $false)
            if ($null -ne $protoCheck) {
                $protoCheck.Dispose()
                [Microsoft.Win32.Registry]::CurrentUser.DeleteSubKeyTree($regScope.ProtocolSubKey, $false)
                $protocolStatus = 'removed'
            } else {
                $protocolStatus = 'already-absent'
            }
        } elseif ($existingCmd -ieq $integrations.ProtocolCommand -or (Test-CommandPointsInsideRoot $existingCmd $Locations.Root)) {
            [Microsoft.Win32.Registry]::CurrentUser.DeleteSubKeyTree($regScope.ProtocolSubKey, $false)
            $protocolStatus = 'removed'
        } else {
            $protocolStatus = 'preserved-foreign'
        }
    }

    return [pscustomobject]@{
        Startup = $startupStatus
        Protocol = $protocolStatus
    }
}

function Stop-OwnedProcesses([string]$RootPath) {
    $prefix = [IO.Path]::GetFullPath($RootPath).TrimEnd('\') + '\versions\'
    $stopped = [Collections.Generic.List[int]]::new()
    $owned = [Collections.Generic.List[Diagnostics.Process]]::new()
    $processes = @(Get-Process -Name HarborDock -ErrorAction SilentlyContinue)
    try {
        foreach ($proc in $processes) {
            if ($proc.HasExited) { continue }
            $exePath = $proc.Path
            if (!$exePath -or !$exePath.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) { continue }
            $owned.Add($proc)
            if (![HarborDockAtomicStateFile]::RequestDockExit($proc.Id) -and !$proc.HasExited) {
                [void]$proc.CloseMainWindow()
            }
        }
        foreach ($proc in $owned) {
            if (!$proc.WaitForExit(10000)) {
                throw 'HarborDock did not finish releasing the desktop. Exit it from the tray, then retry uninstall.'
            }
            $stopped.Add($proc.Id)
        }
    } finally {
        foreach ($proc in $processes) { $proc.Dispose() }
    }
    return @($stopped.ToArray())
}

function Sync-IntegrationsForState($Locations, $State, $RegScope, [bool]$WantStartup, [bool]$WantProtocol, [switch]$AllowRepairDrift) {
    $integrations = Get-StateIntegrations $State
    if (-not [string]::IsNullOrWhiteSpace($integrations.RegistryPrefix) -and
        -not [string]::IsNullOrWhiteSpace($RegScope.Prefix) -and
        $integrations.RegistryPrefix -ine $RegScope.Prefix) {
        throw 'RegistryPrefix does not match the recorded isolated QA prefix for this install'
    }
    $effectivePrefix = if (-not [string]::IsNullOrWhiteSpace($RegScope.Prefix)) {
        $RegScope.Prefix
    } else {
        $integrations.RegistryPrefix
    }
    $effectiveScope = Get-RegistryScope $effectivePrefix
    $activeExe = Get-ActiveExecutablePath $Locations $State
    $clearedStartup = $false
    if ($Action -in @('Upgrade', 'Rollback')) {
        $existingRun = Read-HkcuStringValue $effectiveScope.RunSubKey $script:StartupValueName
        if (Test-InstalledStartup $Locations $State $existingRun) {
            $WantStartup = $true
        } elseif (-not $WantStartup -and $null -eq $existingRun) {
            if ($integrations.StartupOwned -or -not [string]::IsNullOrWhiteSpace($integrations.StartupCommand)) {
                $integrations.StartupOwned = $false
                $integrations.StartupCommand = ''
                $clearedStartup = $true
            }
        } elseif ($integrations.StartupOwned -or $WantStartup) {
            if ($null -ne $existingRun) { throw 'Unrecognized startup command; original retained' }
        }
    }
    $null = Assert-StartupRegistrationAllowed $Locations $effectiveScope $integrations $WantStartup -AllowRepairDrift:$AllowRepairDrift
    $null = Assert-ProtocolRegistrationAllowed $Locations $effectiveScope $integrations $WantProtocol -AllowRepairDrift:$AllowRepairDrift
    $startupState = Sync-StartupRegistration $Locations $effectiveScope $integrations $activeExe $WantStartup -AllowRepairDrift:$AllowRepairDrift
    $protocolState = Sync-ProtocolRegistration $Locations $effectiveScope $integrations $activeExe $WantProtocol -AllowRepairDrift:$AllowRepairDrift
    if ($clearedStartup -or $integrations.StartupOwned -or $integrations.ProtocolOwned) {
        if ($integrations.StartupOwned -or $integrations.ProtocolOwned) {
            $integrations.RegistryPrefix = $effectiveScope.Prefix
        }
        Set-StateIntegrations $State $integrations
    }
    if ($clearedStartup -and $startupState -eq 'unmanaged') {
        $startupState = 'cleared'
    }
    return [pscustomobject]@{
        Startup = $startupState
        Protocol = $protocolState
    }
}

function Install-OrUpgrade($Locations, $State, [string]$Operation, [string]$PackagePath, [string]$ExpectedHash, $RegScope, [bool]$WantStartup, [bool]$WantProtocol) {
    if ($Operation -eq 'Upgrade' -and $null -eq $State) {
        throw 'Upgrade requires an already installed active version'
    }
    $package = Get-VerifiedPackage $PackagePath $ExpectedHash
    if ($ExpectedNextVersion -and $package.Version -cne $ExpectedNextVersion) { throw 'Unexpected upgrade package version' }
    if ($null -eq $State) { $State = New-InitialState $Locations.Root }
    $existing = Find-VersionRecord $State $package.Version
    if ($null -ne $existing) {
        if ($existing.ZipSHA256 -cne $package.ZipSHA256 -or $existing.ExeSHA256 -cne $package.ExeSHA256) {
            throw 'That version is already installed with different package bytes'
        }
        $changed = $false
        if ([string]$State.ActiveVersion -cne $package.Version) {
            Set-ActiveVersion $State $package.Version
            $changed = $true
        }
        $sync = Sync-IntegrationsForState $Locations $State $RegScope $WantStartup $WantProtocol
        if ($changed -or $WantStartup -or $WantProtocol -or $sync.Startup -in @('registered', 'cleared') -or $sync.Protocol -eq 'registered') {
            Write-State $Locations.State $State
        }
        return [pscustomobject]@{ State = $State; Integrations = $sync }
    }

    $newRoot = $false
    $stage = Join-Path $Locations.Versions ('.staging-' + [guid]::NewGuid().ToString('N'))
    $destination = Join-Path $Locations.Versions $package.Version
    $moved = $false
    try {
        if (-not (Test-Path -LiteralPath $Locations.Root -PathType Container)) {
            [void][IO.Directory]::CreateDirectory($Locations.Programs)
            Assert-DirectoryOrMissing $Locations.Root 'HarborDock install directory'
            # Do not silently adopt a directory that appeared during verification.
            [void](New-Item -Path $Locations.Programs -Name 'HarborDock' -ItemType Directory -ErrorAction Stop)
            $newRoot = $true
            [void][IO.Directory]::CreateDirectory($Locations.Versions)
        }
        Assert-NotReparsePoint $Locations.Versions 'Installed versions directory'
        Assert-NotReparsePoint $destination 'Version destination'
        if ($null -ne (Get-PathAttributes $destination)) { throw 'An unowned directory already uses the requested version name' }
        [void][IO.Directory]::CreateDirectory($stage)
        Expand-VerifiedPackage $package $stage
        $exe = Join-Path $stage 'HarborDock.exe'
        if (-not (Test-Path -LiteralPath $exe -PathType Leaf) -or (Get-Sha256 $exe) -cne $package.ExeSHA256) {
            throw 'Extracted executable does not match the verified portable ZIP'
        }
        if ((Get-ExecutableVersion $exe) -cne $package.Title) {
            throw 'Extracted executable version does not match portable metadata'
        }
        $tree = @(Get-TreeSnapshot $stage)
        [IO.Directory]::Move($stage, $destination)
        $moved = $true
        $record = [pscustomobject]@{
            Version = $package.Version
            ZipSHA256 = $package.ZipSHA256
            ExeSHA256 = $package.ExeSHA256
            Entries = $tree
        }
        $State.Versions = @(@($State.Versions) + @($record))
        Set-ActiveVersion $State $package.Version
        $sync = Sync-IntegrationsForState $Locations $State $RegScope $WantStartup $WantProtocol
        Write-State $Locations.State $State
        return [pscustomobject]@{ State = $State; Integrations = $sync }
    } catch {
        if (Test-Path -LiteralPath $stage -PathType Container) { Remove-DirectorySafely $stage }
        if ($moved -and (Test-Path -LiteralPath $destination -PathType Container)) {
            Remove-DirectorySafely $destination
        }
        if ($newRoot) {
            if (Test-Path -LiteralPath $Locations.Versions -PathType Container) {
                [IO.Directory]::Delete($Locations.Versions, $false)
            }
            if (Test-Path -LiteralPath $Locations.State -PathType Leaf) {
                [IO.File]::Delete($Locations.State)
            }
            [IO.Directory]::Delete($Locations.Root, $false)
        }
        throw
    }
}

function Repair-ActiveVersion($Locations, $State, [string]$PackagePath, [string]$ExpectedHash, $RegScope, [bool]$WantStartup, [bool]$WantProtocol) {
    if ($null -eq $State) {
        throw 'Repair requires an already installed HarborDock ownership state'
    }
    $activeVersion = [string]$State.ActiveVersion
    $record = Find-VersionRecord $State $activeVersion
    if ($null -eq $record) {
        throw 'Active version record is missing from ownership state'
    }

    $activeDir = Join-Path $Locations.Versions $activeVersion
    $filesNeedRepair = $false
    try {
        if (-not (Test-Path -LiteralPath $Locations.Versions -PathType Container)) {
            $filesNeedRepair = $true
        } else {
            Assert-DirectoryOrMissing $activeDir 'Installed version directory'
            Assert-VersionMatches $record $activeDir
        }
    } catch {
        $filesNeedRepair = $true
    }

    $repairedFiles = $false
    if ($filesNeedRepair) {
        if ([string]::IsNullOrWhiteSpace($PackagePath) -or [string]::IsNullOrWhiteSpace($ExpectedHash)) {
            throw 'Active version files are missing or damaged; supply -ZipPath and -ExpectedSHA256 matching the active version to repair'
        }
        $package = Get-VerifiedPackage $PackagePath $ExpectedHash
        if ($package.Version -cne $activeVersion -or $package.ZipSHA256 -cne $record.ZipSHA256 -or $package.ExeSHA256 -cne $record.ExeSHA256) {
            throw 'Repair package does not match the recorded active version identity and hashes'
        }
        $null = Stop-OwnedProcesses $Locations.Root
        if (-not (Test-Path -LiteralPath $Locations.Versions -PathType Container)) {
            [void][IO.Directory]::CreateDirectory($Locations.Versions)
        }
        $stage = Join-Path $Locations.Versions ('.repair-' + [guid]::NewGuid().ToString('N'))
        $backup = Join-Path $Locations.Versions ('.broken-' + [guid]::NewGuid().ToString('N'))
        $backedUp = $false
        $movedIn = $false
        try {
            [void][IO.Directory]::CreateDirectory($stage)
            Expand-VerifiedPackage $package $stage
            $exe = Join-Path $stage 'HarborDock.exe'
            if (-not (Test-Path -LiteralPath $exe -PathType Leaf) -or (Get-Sha256 $exe) -cne $package.ExeSHA256) {
                throw 'Repaired executable does not match the verified portable ZIP'
            }
            if ((Get-ExecutableVersion $exe) -cne $package.Title) {
                throw 'Repaired executable version does not match portable metadata'
            }
            $tree = @(Get-TreeSnapshot $stage)
            if (Test-Path -LiteralPath $activeDir -PathType Container) {
                Assert-NotReparsePoint $activeDir 'Active version directory'
                [IO.Directory]::Move($activeDir, $backup)
                $backedUp = $true
            }
            [IO.Directory]::Move($stage, $activeDir)
            $movedIn = $true
            $record.Entries = $tree
            $repairedFiles = $true
            if ($backedUp -and (Test-Path -LiteralPath $backup -PathType Container)) {
                Remove-DirectorySafely $backup
                $backedUp = $false
            }
        } catch {
            if ($movedIn -and (Test-Path -LiteralPath $activeDir -PathType Container)) {
                Remove-DirectorySafely $activeDir
            }
            if ($backedUp -and (Test-Path -LiteralPath $backup -PathType Container)) {
                [IO.Directory]::Move($backup, $activeDir)
            }
            if (Test-Path -LiteralPath $stage -PathType Container) {
                Remove-DirectorySafely $stage
            }
            throw
        }
    } elseif ($PackagePath -or $ExpectedHash) {
        $package = Get-VerifiedPackage $PackagePath $ExpectedHash
        if ($package.Version -cne $activeVersion -or $package.ZipSHA256 -cne $record.ZipSHA256 -or $package.ExeSHA256 -cne $record.ExeSHA256) {
            throw 'Repair package does not match the recorded active version identity and hashes'
        }
    }

    $sync = Sync-IntegrationsForState $Locations $State $RegScope $WantStartup $WantProtocol -AllowRepairDrift
    Write-State $Locations.State $State
    return [pscustomobject]@{
        State = $State
        RepairedFiles = $repairedFiles
        Integrations = $sync
    }
}

function Invoke-Installer {
    if ($ExpectedActiveVersion -or $ExpectedNextVersion) {
        if ($Action -notin @('Upgrade','Rollback') -or $ExpectedActiveVersion -cnotmatch $script:VersionPattern -or
            $ExpectedNextVersion -cnotmatch $script:VersionPattern -or $ExpectedActiveVersion -ceq $ExpectedNextVersion) {
            throw 'Expected versions must identify an upgrade or rollback between different versions'
        }
    }
    if ($Action -ceq 'SupportScope') {
        if ($VersionOnly -or $ZipPath -or $ExpectedSHA256 -or $RegisterStartup -or $RegisterProtocol -or $RegistryPrefix) {
            throw 'SupportScope accepts only optional -SimulateArch and -SimulateBuild'
        }
        $scope = Get-SupportScope $SimulateArch $SimulateBuild
        if (-not $scope.Supported) {
            [Console]::Out.WriteLine(($scope | ConvertTo-Json -Depth 8 -Compress))
            throw ('Unsupported platform: ' + ($scope.UnsupportedReasons -join '; '))
        }
        return $scope
    }

    if ($VersionOnly -and $Action -cne 'Launch') { throw 'VersionOnly is valid only with Launch' }
    if ($Action -notin @('Install', 'Upgrade', 'Repair') -and ($ZipPath -or $ExpectedSHA256)) {
        throw 'Portable ZIP arguments are valid only with Install, Upgrade, or Repair'
    }
    if (($RegisterStartup -or $RegisterProtocol) -and $Action -notin @('Install', 'Upgrade', 'Repair')) {
        throw 'RegisterStartup and RegisterProtocol are valid only with Install, Upgrade, or Repair'
    }

    $regScope = Get-RegistryScope $RegistryPrefix
    if ($Action -in @('Install', 'Upgrade', 'Repair')) {
        $null = Assert-SupportedPlatform $SimulateArch $SimulateBuild
    }

    $locations = Get-InstallLocations
    $mutex = Enter-InstallMutex $locations.Local
    try {
        $state = if ($Action -ceq 'Repair') {
            Assert-OwnedRoot $locations -AllowDamagedVersion
        } else {
            Assert-OwnedRoot $locations
        }
        $integrations = $null
        if ($ExpectedActiveVersion -and ($null -eq $state -or $state.ActiveVersion -cne $ExpectedActiveVersion)) {
            throw 'The active installation has changed. Recheck the running version.'
        }
        switch ($Action) {
            { $_ -in @('Install', 'Upgrade') } {
                $outcome = Install-OrUpgrade $locations $state $Action $ZipPath $ExpectedSHA256 $regScope ([bool]$RegisterStartup) ([bool]$RegisterProtocol)
                $state = $outcome.State
                $integrations = $outcome.Integrations
                break
            }
            'Repair' {
                $outcome = Repair-ActiveVersion $locations $state $ZipPath $ExpectedSHA256 $regScope ([bool]$RegisterStartup) ([bool]$RegisterProtocol)
                return [pscustomobject]@{
                    Action = 'Repair'
                    ActiveVersion = [string]$outcome.State.ActiveVersion
                    InstalledVersions = @($outcome.State.Versions | ForEach-Object { [string]$_.Version })
                    RepairedFiles = [bool]$outcome.RepairedFiles
                    Startup = $outcome.Integrations.Startup
                    Protocol = $outcome.Integrations.Protocol
                }
            }
            'Status' {
                if ($null -eq $state) {
                    return [pscustomobject]@{ Action = 'Status'; ActiveVersion = ''; InstalledVersions = @() }
                }
                $versions = @($state.Versions | ForEach-Object { [string]$_.Version })
                $integ = Get-StateIntegrations $state
                if ($integ.StartupOwned -or $integ.ProtocolOwned) {
                    return [pscustomobject]@{
                        Action = 'Status'
                        ActiveVersion = [string]$state.ActiveVersion
                        InstalledVersions = $versions
                        StartupOwned = [bool]$integ.StartupOwned
                        ProtocolOwned = [bool]$integ.ProtocolOwned
                    }
                }
                return [pscustomobject]@{ Action = 'Status'; ActiveVersion = [string]$state.ActiveVersion; InstalledVersions = $versions }
            }
            'Launch' {
                if ($null -eq $state) { throw 'No active HarborDock version is installed' }
                $exe = Get-ActiveExecutablePath $locations $state
                if ($VersionOnly) {
                    $title = Get-ExecutableVersion $exe
                    if ($title -cne ('HarborDesk Dock ' + $state.ActiveVersion)) { throw 'Installed EXE version mismatch' }
                    return [pscustomobject]@{ Action = 'Launch'; ActiveVersion = $state.ActiveVersion; Version = $title }
                }
                $process = Start-Process -FilePath $exe -PassThru
                return [pscustomobject]@{ Action = 'Launch'; ActiveVersion = [string]$state.ActiveVersion; ProcessId = $process.Id }
            }
            'Rollback' {
                if ($null -eq $state -or @($state.History).Count -eq 0) { throw 'No earlier active version is available for rollback' }
                $history = [Collections.Generic.List[string]]::new()
                foreach ($prior in @($state.History)) { $history.Add([string]$prior) }
                $target = $history[$history.Count - 1]
                if ($ExpectedNextVersion -and $target -cne $ExpectedNextVersion) { throw 'Unexpected rollback target' }
                $history.RemoveAt($history.Count - 1)
                $current = [string]$state.ActiveVersion
                if ($current) { $history.Add($current) }
                $state.History = @($history.ToArray() | Select-Object -Last 50)
                $state.ActiveVersion = $target
                $integrations = Sync-IntegrationsForState $locations $state $regScope $false $false
                Write-State $locations.State $state
                break
            }
            'Uninstall' {
                if ($null -eq $state) { return [pscustomobject]@{ Action = 'Uninstall'; Removed = $false } }
                $stoppedPids = @(Stop-OwnedProcesses $locations.Root)
                $cleanedReg = Remove-OwnedRegistrations $locations $state $regScope
                foreach ($record in @($state.Versions)) {
                    $directory = Join-Path $locations.Versions ([string]$record.Version)
                    Remove-DirectorySafely $directory
                }
                [IO.Directory]::Delete($locations.Versions, $false)
                [IO.File]::Delete($locations.State)
                [IO.Directory]::Delete($locations.Root, $false)
                if ($cleanedReg.Startup -ne 'unmanaged' -or $cleanedReg.Protocol -ne 'unmanaged' -or $stoppedPids.Count -gt 0) {
                    return [pscustomobject]@{
                        Action = 'Uninstall'
                        Removed = $true
                        Startup = $cleanedReg.Startup
                        Protocol = $cleanedReg.Protocol
                        StoppedProcessIds = $stoppedPids
                    }
                }
                return [pscustomobject]@{ Action = 'Uninstall'; Removed = $true }
            }
        }
        $out = [ordered]@{
            Action = $Action
            ActiveVersion = [string]$state.ActiveVersion
            InstalledVersions = @($state.Versions | ForEach-Object { [string]$_.Version })
        }
        if ($null -ne $integrations -and ($integrations.Startup -ne 'unmanaged' -or $integrations.Protocol -ne 'unmanaged')) {
            $out['Startup'] = $integrations.Startup
            $out['Protocol'] = $integrations.Protocol
        }
        return [pscustomobject]$out
    } finally {
        if ($null -ne $mutex) {
            $mutex.ReleaseMutex()
            $mutex.Dispose()
        }
    }
}

try {
    $result = Invoke-Installer
    $result | ConvertTo-Json -Depth 8 -Compress
} catch {
    [Console]::Error.WriteLine('ERROR: ' + $_.Exception.Message)
    exit 1
}
