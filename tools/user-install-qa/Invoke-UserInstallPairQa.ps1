#requires -Version 5.1
[CmdletBinding()]
param(
    [switch]$LibraryOnly,
    [switch]$Worker,
    [ValidateSet('Both', 'Current')][string]$Hosts = 'Both',
    [string]$FirstCommit = '6419d504b35b29c879a1c8a42dbaa368404c1b51',
    [ValidatePattern('^[a-fA-F0-9]{64}$')][string]$FirstManifestSHA256 = '81921b689bf288ce0628a5dd899640c994767902b99aa004e429fc604b57d074',
    [string]$SecondCommit = '00e14e01d7226a70e555e7d7cbd01bccfed8805e',
    [ValidatePattern('^[a-fA-F0-9]{64}$')][string]$SecondManifestSHA256 = 'e40d5eb0cfe93d160b136796584e15f1285025e5f20d0733e20d78e2386644c1',
    [string]$InstallerCommit = 'fddefca39c840f5c2f300d4b10eaa000c0bcbcdb',
    [ValidatePattern('^[a-fA-F0-9]{64}$')][string]$InstallerSHA256 = 'a396795852953c16fef571d905643185fd31c6117f66a6d978c6e07a7a76ae90',
    [string]$ProxyUri,
    [string]$ReportPath,
    [string]$Installer,
    [string]$InstallerRoot,
    [string]$InstallerZipPath,
    [string]$FirstZip,
    [string]$FirstSums,
    [string]$FirstZipSHA256,
    [string]$FirstVersion,
    [string]$SecondZip,
    [string]$SecondSums,
    [string]$SecondZipSHA256,
    [string]$SecondVersion
)

Set-StrictMode -Version 3.0
$ErrorActionPreference = 'Stop'
$script:InvocationParameters = @{}
foreach ($key in $PSBoundParameters.Keys) { $script:InvocationParameters[$key] = $PSBoundParameters[$key] }

$script:InstallerFiles = [ordered]@{
    'LICENSE' = '0d96a4ff68ad6d4b6f1f30f713b18d5184912ba8dd389f86aa7710db079abcb0'
    'docs/validation/portable-19.json' = 'a6ea45ab234d2d230351948d4062a7045ec7719814ea7facaf94696a974b5e19'
    'docs/validation/portable-20.json' = 'bae395e88e920f7c25782d351b652807da8c09b3396aa2b030b7c40e20cec399'
    'tools/user-install/HarborDock-UserInstall.ps1' = 'e75fbccefc1a63c8c629c5a7d5424e118af2f515a0502d9d85b8ec5c56ff579f'
    'tools/user-install/README.md' = '616af3729cb791329bc56bf83ffc7449099aff2c1d1db609919420d7348c1522'
    'tools/user-install/test-user-install.ps1' = '67c2807faefc21cb987947ef4ec582e6e670eefc544df7c4045605ebcacc46fa'
    'tools/verify-portable.ps1' = 'a8ab8a796f9924644f6b24c0accebf3e35e69b34daca7800502f8317c16d840d'
}

$script:InstallerArchivePath = 'artifacts/user-install20-1/HarborDock-user-install-20.1.zip'
$script:MaximumDownloadBytes = 256MB
$script:TestAssertions = 0
$script:InstallerCalls = 0
$script:Phase = 'initialize'
$script:QaRoot = [IO.Path]::GetFullPath($PSScriptRoot).TrimEnd('\')
$script:TemporaryDirectoryPrefix = 'harbordock-user-install-qa-'

function Assert-True([bool]$Condition, [string]$Message) {
    $script:TestAssertions++
    if (-not $Condition) { throw "Assertion failed: $Message" }
}

function Get-Sha256([string]$Path) {
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Get-StreamSHA256([IO.Stream]$Stream) {
    $algorithm = [Security.Cryptography.SHA256]::Create()
    try { return [BitConverter]::ToString($algorithm.ComputeHash($Stream)).Replace('-', '').ToLowerInvariant() }
    finally { $algorithm.Dispose() }
}

function Get-FullPath([string]$Path) {
    return [IO.Path]::GetFullPath($Path).TrimEnd('\')
}

function Assert-NotReparse([string]$Path) {
    $current = Get-FullPath $Path
    while ($current) {
        $attributes = $null
        try { $attributes = [IO.File]::GetAttributes($current) }
        catch [IO.FileNotFoundException] { }
        catch [IO.DirectoryNotFoundException] { }
        if ($null -ne $attributes -and ($attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw 'Test input or directory contains a reparse point' }
        $current = [IO.Path]::GetDirectoryName($current)
    }
}

function Get-PlainFiles([string]$Directory) {
    $pending = [Collections.Generic.Stack[string]]::new()
    $pending.Push($Directory)
    while ($pending.Count -gt 0) {
        $current = $pending.Pop()
        $attributes = [IO.File]::GetAttributes($current)
        if (($attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw 'Refusing to traverse a reparse point' }
        if (($attributes -band [IO.FileAttributes]::Directory) -ne 0) {
            foreach ($entry in (Get-ChildItem -LiteralPath $current -Force)) { $pending.Push($entry.FullName) }
        } else { $current }
    }
}

function Assert-CleanupTree([string]$Directory, [string]$Parent, [string]$Name) {
    $full = Get-FullPath $Directory
    Assert-True ($Parent -ceq (Get-FullPath ([IO.Path]::GetTempPath())) -and
        $Name.StartsWith($script:TemporaryDirectoryPrefix, [StringComparison]::Ordinal) -and
        $Name.Substring($script:TemporaryDirectoryPrefix.Length) -cmatch '^[0-9a-f]{32}$') 'Cleanup parent is the system temporary directory and the name carries this run GUID'
    Assert-True ([IO.Path]::GetDirectoryName($full) -ceq $Parent -and (Split-Path -Leaf $full) -ceq $Name) 'Cleanup target is the exact temporary GUID directory'
    Assert-NotReparse $full
    $null = @(Get-PlainFiles $full)
    Remove-Item -LiteralPath $full -Recurse -Force
    Assert-True (-not (Test-Path -LiteralPath $full)) 'Temporary test directory was removed'
}

function Get-RawUri([string]$Commit, [string]$RelativePath) {
    if ($Commit -cnotmatch '^[0-9a-fA-F]{40}$') { throw 'Artifact source commit must be a full 40-character hash' }
    return "https://raw.githubusercontent.com/gypg/HarborDesk/$Commit/$RelativePath"
}

function Download-Immutable([string]$Uri, [string]$Destination) {
    $parsed = [uri]$Uri
    if ($parsed.Scheme -cne 'https' -or $parsed.Host -cne 'raw.githubusercontent.com') { throw 'Only fixed HTTPS raw.githubusercontent.com artifacts are accepted' }
    $client = New-Object Net.WebClient
    try {
        if (-not [string]::IsNullOrWhiteSpace($script:ProxyUri)) {
            $proxy = New-Object Net.WebProxy($script:ProxyUri)
            $proxy.Credentials = [Net.CredentialCache]::DefaultCredentials
            $client.Proxy = $proxy
        }
        $client.DownloadFile($Uri, $Destination)
        if ((Get-Item -LiteralPath $Destination).Length -gt $script:MaximumDownloadBytes) { throw 'Downloaded artifact exceeds its size limit' }
    } finally { $client.Dispose() }
}

function Read-PublishedManifest([string]$Path, [string]$ExpectedHash) {
    Assert-True ((Get-Sha256 $Path) -ceq $ExpectedHash.ToLowerInvariant()) 'Pinned publication SHA256SUMS bytes match'
    $encoding = [Text.UTF8Encoding]::new($false, $true)
    $text = $encoding.GetString([IO.File]::ReadAllBytes($Path))
    $records = @()
    $names = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($line in ($text -split '\r?\n')) {
        if ([string]::IsNullOrWhiteSpace($line)) { continue }
        $lineMatch = [regex]::Match($line, '^([0-9a-fA-F]{64})  ([A-Za-z0-9._-]+)$')
        if (-not $lineMatch.Success) { throw 'Publication checksum manifest syntax is invalid' }
        if (-not $names.Add($lineMatch.Groups[2].Value) -or $lineMatch.Groups[2].Value -in @('.', '..')) { throw 'Publication checksum manifest has a duplicate or unsafe name' }
        $records += [pscustomobject]@{ Sha256 = $lineMatch.Groups[1].Value.ToLowerInvariant(); Name = $lineMatch.Groups[2].Value }
    }
    $packages = @($records | Where-Object { $_.Name -cmatch '^HarborDock-\d+\.\d+\.\d+-preview\.\d+-windows-x64-(candidate|public)\.zip$' })
    Assert-True ($packages.Count -eq 1) 'Publication manifest contains exactly one Windows x64 portable ZIP'
    $versionMatch = [regex]::Match($packages[0].Name, '^HarborDock-(\d+\.\d+\.\d+-preview\.\d+)-windows-x64-(candidate|public)\.zip$')
    Assert-True ($versionMatch.Success) 'Portable ZIP name carries a parseable release version'
    return [pscustomobject]@{
        Version = $versionMatch.Groups[1].Value
        Distribution = $versionMatch.Groups[2].Value
        Name = $packages[0].Name
        ZipSHA256 = $packages[0].Sha256
        Lines = $records.Count
    }
}

function Compare-ReleaseVersions([string]$First, [string]$Second) {
    $pattern = '^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)-preview\.(0|[1-9]\d*)$'
    $a = [regex]::Match($First, $pattern)
    $b = [regex]::Match($Second, $pattern)
    if (-not $a.Success -or -not $b.Success) { throw 'Portable version is outside the supported HarborDock preview scheme' }
    $aCore = [version]::new([int]$a.Groups[1].Value, [int]$a.Groups[2].Value, [int]$a.Groups[3].Value)
    $bCore = [version]::new([int]$b.Groups[1].Value, [int]$b.Groups[2].Value, [int]$b.Groups[3].Value)
    if ($bCore -lt $aCore -or ($bCore -eq $aCore -and [long]$b.Groups[4].Value -le [long]$a.Groups[4].Value)) {
        throw 'Second portable release must be newer than the first'
    }
    if ($bCore -ne $aCore -or [decimal]$b.Groups[4].Value -ne ([decimal]$a.Groups[4].Value + 1)) {
        throw 'Portable releases must be adjacent previews of the same core version'
    }
}

function Resolve-InputMode([Collections.IDictionary]$Arguments) {
    $localNames = @('FirstZip','FirstZipSHA256','FirstVersion','SecondZip','SecondZipSHA256','SecondVersion')
    $selected = @($localNames | Where-Object { $Arguments.Contains($_) }).Count
    foreach ($internal in @('Installer','InstallerRoot','FirstSums','SecondSums')) {
        if ($Arguments.Contains($internal)) { throw 'Installer, InstallerRoot and Sums parameters are internal worker inputs' }
    }
    if ($selected -eq 0) { return 'immutable-downloads' }
    foreach ($name in $localNames) {
        if (-not $Arguments.Contains($name) -or [string]::IsNullOrWhiteSpace([string]$Arguments[$name])) {
            throw ('Local pair requires FirstZip/FirstZipSHA256/FirstVersion and SecondZip/SecondZipSHA256/SecondVersion; missing ' + $name)
        }
    }
    foreach ($name in @('FirstZipSHA256','SecondZipSHA256')) {
        if ([string]$Arguments[$name] -cnotmatch '^[a-fA-F0-9]{64}$') { throw ('Local pair requires a full trusted SHA256: ' + $name) }
    }
    foreach ($name in @('FirstCommit','FirstManifestSHA256','SecondCommit','SecondManifestSHA256')) {
        if ($Arguments.Contains($name)) { throw 'Local ZIP trust inputs cannot be mixed with download commit or manifest parameters' }
    }
    Compare-ReleaseVersions ([string]$Arguments['FirstVersion']) ([string]$Arguments['SecondVersion'])
    return 'local-verified-packages'
}

function Read-LocalPortableInput([string]$Path, [string]$ExpectedHash, [string]$ExpectedVersion) {
    if ($ExpectedHash -cnotmatch '^[a-fA-F0-9]{64}$') { throw 'Local portable requires a full trusted SHA256' }
    if ($ExpectedVersion -cnotmatch '^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)-preview\.(0|[1-9]\d*)$') {
        throw 'Expected local version is outside the supported HarborDock preview scheme'
    }
    Assert-NotReparse $Path
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { throw 'Local portable ZIP does not exist' }
    $name = Split-Path -Leaf $Path
    if ($name -cne ('HarborDock-' + $ExpectedVersion + '-windows-x64-candidate.zip')) {
        throw 'Local portable ZIP filename does not match the explicit expected version and candidate distribution'
    }
    Assert-True ((Get-Sha256 $Path) -ceq $ExpectedHash.ToLowerInvariant()) 'Local portable ZIP matches its explicit trusted SHA256'
    return [pscustomobject]@{ Name=$name;Version=$ExpectedVersion;Distribution='candidate';ZipSHA256=$ExpectedHash.ToLowerInvariant();Lines=1 }
}

function Get-LocalFingerprint([string]$Path) {
    Assert-NotReparse $Path
    $item = Get-Item -LiteralPath $Path
    if ($item.PSIsContainer) { throw 'Local artifact must be a regular file' }
    return [pscustomobject]@{ Path=$item.FullName;Hash=(Get-Sha256 $Path);Length=$item.Length;Modified=$item.LastWriteTimeUtc.Ticks }
}

function Assert-LocalFingerprint($Fingerprint) {
    $after = Get-LocalFingerprint $Fingerprint.Path
    Assert-True ($after.Hash -ceq $Fingerprint.Hash -and $after.Length -eq $Fingerprint.Length -and $after.Modified -eq $Fingerprint.Modified) 'Local original artifact bytes and modification time remain unchanged'
}

function Copy-VerifiedArtifact([string]$Path, [string]$Destination, [string]$ExpectedHash) {
    Assert-NotReparse $Path
    Assert-NotReparse $Destination
    if ($ExpectedHash -cnotmatch '^[a-fA-F0-9]{64}$') { throw 'Local artifact requires a full trusted SHA256' }
    $input = [IO.File]::Open($Path,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
    try {
        Assert-True ((Get-StreamSHA256 $input) -ceq $ExpectedHash.ToLowerInvariant()) 'Local original artifact matches its trusted digest before copying'
        $input.Position = 0
        $output = [IO.File]::Open($Destination,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
        try { $input.CopyTo($output) } finally { $output.Dispose() }
    } finally { $input.Dispose() }
    Assert-True ((Get-Sha256 $Destination) -ceq $ExpectedHash.ToLowerInvariant()) 'Isolated artifact copy matches the original trusted digest'
}

function Write-LocalTransportManifest([string]$Path, $Descriptor) {
    # This generated checksum line transports the caller's explicit trust digest to workers.
    # It is not publication evidence and is labelled separately in the public receipt.
    $bytes = [Text.UTF8Encoding]::new($false, $true).GetBytes($Descriptor.ZipSHA256 + '  ' + $Descriptor.Name + "`n")
    $output = [IO.File]::Open($Path,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
    try { $output.Write($bytes,0,$bytes.Length) } finally { $output.Dispose() }
    return Get-Sha256 $Path
}

function Expand-VerifiedInstaller([string]$ArchivePath, [string]$Directory) {
    $archive = [IO.Compression.ZipFile]::OpenRead($ArchivePath)
    try {
        $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
        $expectedFiles = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
        $expectedDirectories = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
        foreach ($fileName in $script:InstallerFiles.Keys) {
            [void]$expectedFiles.Add($fileName)
            $parts = $fileName.Split('/')
            for ($index = 1; $index -lt $parts.Count; $index++) {
                [void]$expectedDirectories.Add(($parts[0..($index - 1)] -join '/'))
            }
        }
        $fileCount = 0
        $entryHashes = @{}
        foreach ($entry in $archive.Entries) {
            $archiveName = [string]$entry.FullName
            $isDirectory = $archiveName.EndsWith('/')
            $name = if ($isDirectory) { $archiveName.Substring(0, $archiveName.Length - 1) } else { $archiveName }
            if ([string]::IsNullOrWhiteSpace($name) -or $name.Contains([char]0x5c) -or $name.StartsWith('/') -or
                $name -notmatch '^[A-Za-z0-9._/-]+$' -or $name.Split('/') -contains '..' -or
                $name.Split('/') -contains '.' -or $name.Split('/') -contains '') {
                throw 'Installer ZIP contains an unsafe member path'
            }
            if (-not $seen.Add($name)) { throw 'Installer ZIP contains a duplicate member path' }
            $type = ($entry.ExternalAttributes -shr 16) -band 0xF000
            if ($type -notin @(0, 0x8000, 0x4000) -or ($entry.ExternalAttributes -band 0x400)) { throw 'Installer ZIP contains a reparse or non-regular entry' }
            if ($isDirectory) {
                if (-not $expectedDirectories.Contains($name) -or $entry.Length -ne 0 -or $type -eq 0x8000) {
                    throw 'Installer ZIP contains an unexpected or malformed directory entry'
                }
                continue
            }
            if (-not $expectedFiles.Contains($name) -or $type -eq 0x4000) { throw 'Installer ZIP contains an unrecognized file member' }
            $fileCount++
            $stream = $entry.Open()
            try { $entryHashes[$name] = Get-StreamSHA256 $stream } finally { $stream.Dispose() }
        }
        Assert-True ($fileCount -eq 7 -and $entryHashes.Count -eq 7 -and $expectedFiles.SetEquals([string[]]$entryHashes.Keys)) 'Original published installer ZIP has exactly the seven pinned files'
        foreach ($name in $script:InstallerFiles.Keys) {
            Assert-True ($entryHashes[$name] -ceq $script:InstallerFiles[$name]) 'Original installer member matches its pinned SHA256'
            $destination = Join-Path $Directory ($name.Replace('/', '\'))
            [void][IO.Directory]::CreateDirectory((Split-Path -Parent $destination))
            $entry = @($archive.Entries | Where-Object { $_.FullName -ceq $name })[0]
            $input = $entry.Open()
            try {
                $output = [IO.File]::Open($destination, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
                try { $input.CopyTo($output) } finally { $output.Dispose() }
            } finally { $input.Dispose() }
        }
        return $entryHashes
    } finally { $archive.Dispose() }
}

function Quote-Argument([string]$Argument) {
    $escaped = $Argument -replace '(\\*)"', '$1$1\"'
    $escaped = $escaped -replace '(\\+)$', '$1$1'
    return '"' + $escaped + '"'
}

function Assert-OriginalInstallerRoot([string]$Root, [string]$InstallerPath) {
    $fullRoot = Get-FullPath $Root
    Assert-NotReparse $fullRoot
    Assert-True ((Get-FullPath $InstallerPath) -ceq (Join-Path $fullRoot 'tools\user-install\HarborDock-UserInstall.ps1')) 'Worker uses the installer at the authenticated extraction location'
    $files = @(Get-PlainFiles $fullRoot)
    Assert-True ($files.Count -eq $script:InstallerFiles.Count) 'Extracted installer has exactly the original files'
    foreach ($path in $files) {
        $relative = $path.Substring($fullRoot.Length + 1).Replace('\', '/')
        Assert-True ($script:InstallerFiles.Contains($relative)) 'Extracted installer contains no extra or renamed files'
        Assert-True ((Get-Sha256 $path) -ceq $script:InstallerFiles[$relative]) 'Every extracted installer file matches the original pinned member hash'
    }
}

function Read-VerifiedPortable([string]$Path, $Manifest, [string]$Verifier) {
    Assert-NotReparse $Path
    Assert-True ((Split-Path -Leaf $Path) -ceq $Manifest.Name) 'Downloaded portable name agrees with its pinned checksum manifest'
    Assert-True ((Get-Sha256 $Path) -ceq $Manifest.ZipSHA256) 'Downloaded portable bytes agree with the checksum manifest'
    Assert-True ((Get-Sha256 $Verifier) -ceq $script:InstallerFiles['tools/verify-portable.ps1']) 'Original portable verifier is authenticated before execution'
    $record = @(& $Verifier $Path $Manifest.ZipSHA256)
    Assert-True ($record.Count -eq 1 -and $record[0].ZipSHA256 -ceq $Manifest.ZipSHA256 -and
        $record[0].Version -ceq ('HarborDesk Dock ' + $Manifest.Version)) 'Bundled verifier checks the archive layout, internal version and actual executable hash'
    $archive = [IO.Compression.ZipFile]::OpenRead($Path)
    try {
        $entries = @($archive.Entries | Where-Object { $_.FullName -ceq 'docs/verification.json' })
        Assert-True ($entries.Count -eq 1 -and $entries[0].Length -le 256KB) 'Archive contains one bounded verification record'
        $reader = [IO.StreamReader]::new($entries[0].Open(), [Text.UTF8Encoding]::new($false, $true))
        try { $proof = $reader.ReadToEnd() | ConvertFrom-Json -ErrorAction Stop } finally { $reader.Dispose() }
        Assert-True ($proof.version -ceq $record[0].Version -and $proof.binary_sha256 -ceq $record[0].ExeSHA256) 'Internal version and executable hash match the original verifier result'
        Assert-True ($proof.distribution -ceq $Manifest.Distribution) 'Actual ZIP distribution metadata agrees with the published filename'
        return [pscustomobject]@{
            Version=$record[0].Version
            ZipSHA256=$record[0].ZipSHA256
            ExeSHA256=$record[0].ExeSHA256
            Distribution=$proof.distribution
            Files=$record[0].Files
        }
    } finally { $archive.Dispose() }
}

function Invoke-Process([string]$Executable, [string[]]$Arguments, [string]$WorkingDirectory, [hashtable]$Environment, [int]$TimeoutMilliseconds) {
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = $Executable
    $info.Arguments = (($Arguments | ForEach-Object { Quote-Argument ([string]$_) }) -join ' ')
    $info.WorkingDirectory = $WorkingDirectory
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.StandardOutputEncoding = [Text.UTF8Encoding]::new($false)
    $info.StandardErrorEncoding = [Text.UTF8Encoding]::new($false)
    foreach ($key in $Environment.Keys) { $info.EnvironmentVariables[$key] = [string]$Environment[$key] }
    $process = [Diagnostics.Process]::new()
    $process.StartInfo = $info
    try {
        if (-not $process.Start()) { throw 'Could not start test process' }
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit($TimeoutMilliseconds)) {
            $process.Kill()
            $null = $process.WaitForExit(5000)
            throw 'Child test process timed out'
        }
        $null = $stdout.Wait(5000)
        $null = $stderr.Wait(5000)
        return [pscustomobject]@{ ExitCode=$process.ExitCode; Stdout=$stdout.Result.Trim(); Stderr=$stderr.Result.Trim() }
    } finally { $process.Dispose() }
}

function Invoke-Worker([string]$PowerShellExe, [string]$Root, [string]$InstallerPath, [string]$ExtractedRoot, $First, $FirstManifest, [string]$FirstZip, $Second, $SecondManifest, [string]$SecondZip) {
    $arguments = @(
        '-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass','-File',$script:ThisScript,'-Worker',
        '-Installer',$InstallerPath,'-InstallerRoot',$ExtractedRoot,
        '-FirstZip',$FirstZip,'-FirstSums',$FirstManifest,'-FirstZipSHA256',$First.ZipSHA256,
        '-FirstVersion',$First.Version,
        '-FirstManifestSHA256',$script:FirstManifestHash,
        '-SecondZip',$SecondZip,'-SecondSums',$SecondManifest,'-SecondZipSHA256',$Second.ZipSHA256,
        '-SecondVersion',$Second.Version,
        '-SecondManifestSHA256',$script:SecondManifestHash
    )
    $environment = @{ PSModulePath = Join-Path (Split-Path -Parent $PowerShellExe) 'Modules' }
    $result = Invoke-Process $PowerShellExe $arguments $Root $environment 600000
    if ($result.ExitCode -ne 0) {
        $detail = [string]$result.Stderr
        if ([string]::IsNullOrWhiteSpace($detail)) { $detail = $result.Stdout }
        throw ("{0} worker failed: {1}" -f [IO.Path]::GetFileName($PowerShellExe), (Redact-LocalPaths $detail.Trim()))
    }
    if (-not [string]::IsNullOrWhiteSpace($result.Stderr)) { throw 'Worker wrote unexpected stderr' }
    try { return ($result.Stdout | ConvertFrom-Json -ErrorAction Stop) }
    catch { throw 'Worker did not return a single JSON report' }
}

function Redact-LocalPaths([string]$Text) {
    $text = $Text -replace '(?i)(?:[A-Z]:\\|\\\\)[^\s,;"'']+', '[local-path]'
    return $text
}

function Resolve-QaReportPath([string]$Path) {
    $full = [IO.Path]::GetFullPath($Path)
    if (-not $full.StartsWith($script:QaRoot + '\', [StringComparison]::OrdinalIgnoreCase) -or
        [IO.Path]::GetFileName($full) -cnotmatch '^[A-Za-z0-9][A-Za-z0-9._-]*\.json$') {
        throw 'Independent JSON report must be written inside tools/user-install-qa'
    }
    Assert-NotReparse $full
    if (Test-Path -LiteralPath $full) { throw 'Refusing to overwrite an existing independent QA report' }
    $parent = [IO.Path]::GetDirectoryName($full)
    $existing = $parent
    while (-not (Test-Path -LiteralPath $existing)) { $existing = [IO.Path]::GetDirectoryName($existing) }
    Assert-NotReparse $existing
    [void][IO.Directory]::CreateDirectory($parent)
    Assert-NotReparse $parent
    return $full
}

function Assert-PublicReceipt($Value) {
    if ($null -eq $Value) { return }
    if ($Value -is [string]) {
        if ($Value -match '(?i)(?:^|[\s"''=(])[A-Z]:[\\/]|(?:^|[\s"''=(])\\\\[^\\\s]') {
            throw 'Independent QA receipt must not contain local paths'
        }
    } elseif ($Value -is [pscustomobject]) {
        foreach ($property in $Value.PSObject.Properties) {
            if ($property.Name -imatch '^(username|user_name|userprofile|user_profile|computer_name|machine_name)$') {
                throw 'Independent QA receipt must not contain local identity fields'
            }
            Assert-PublicReceipt $property.Value
        }
    } elseif ($Value -is [Collections.IEnumerable]) {
        foreach ($item in $Value) { Assert-PublicReceipt $item }
    }
}

function Write-QaReport([string]$Path, $Receipt) {
    $full = Resolve-QaReportPath $Path
    $json = $Receipt | ConvertTo-Json -Depth 16
    $decoded = $json | ConvertFrom-Json -ErrorAction Stop
    Assert-PublicReceipt $decoded
    $pending = $full + '.pending-' + [guid]::NewGuid().ToString('N')
    try {
        $output = [IO.File]::Open($pending,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
        try {
            $bytes = [Text.UTF8Encoding]::new($false, $true).GetBytes($json + "`n")
            $output.Write($bytes,0,$bytes.Length)
            $output.Flush($true)
        } finally { $output.Dispose() }
        [IO.File]::Move($pending, $full)
    } finally {
        if (Test-Path -LiteralPath $pending -PathType Leaf) { Remove-Item -LiteralPath $pending -Force }
    }
    return $json
}

function Assert-ChildInputs([string]$Root, [string]$InstallerPath, [string]$ExtractedRoot, [string]$FirstZip, [string]$FirstSums, [string]$SecondZip, [string]$SecondSums, [string]$FirstZipHash, [string]$SecondZipHash) {
    foreach ($path in @($Root,$InstallerPath,$ExtractedRoot,$FirstZip,$FirstSums,$SecondZip,$SecondSums)) { Assert-NotReparse $path }
    Assert-OriginalInstallerRoot $ExtractedRoot $InstallerPath
    Assert-True ((Get-Sha256 $FirstSums) -ceq $script:FirstManifestHash) 'First release manifest bytes match their immutable digest'
    Assert-True ((Get-Sha256 $SecondSums) -ceq $script:SecondManifestHash) 'Second release manifest bytes match their immutable digest'
    Assert-True ((Get-Sha256 $FirstZip) -ceq $FirstZipHash.ToLowerInvariant()) 'First downloaded original package matches its release manifest'
    Assert-True ((Get-Sha256 $SecondZip) -ceq $SecondZipHash.ToLowerInvariant()) 'Second downloaded original package matches its release manifest'
    $firstRecord = @(Read-VerifiedPortable $FirstZip (Read-PublishedManifest $FirstSums $script:FirstManifestHash) $script:Verifier)
    Assert-True ($firstRecord.Count -eq 1 -and $firstRecord[0].ZipSHA256 -ceq $FirstZipHash.ToLowerInvariant()) 'Bundled portable verifier accepts the first original package'
    $secondRecord = @(Read-VerifiedPortable $SecondZip (Read-PublishedManifest $SecondSums $script:SecondManifestHash) $script:Verifier)
    Assert-True ($secondRecord.Count -eq 1 -and $secondRecord[0].ZipSHA256 -ceq $SecondZipHash.ToLowerInvariant()) 'Bundled portable verifier accepts the second original package'
    Assert-True ($firstRecord[0].Version -ceq ('HarborDesk Dock ' + $script:FirstVersion) -and $secondRecord[0].Version -ceq ('HarborDesk Dock ' + $script:SecondVersion)) 'Versions are parsed and validated by the bundled verifier from the actual ZIP bytes'
    Assert-True ($firstRecord[0].ExeSHA256 -ceq $script:FirstExeHash -and $secondRecord[0].ExeSHA256 -ceq $script:SecondExeHash) 'Original ZIP executable hashes agree with each verified internal record'
    Assert-True ((Get-FileHash -LiteralPath $InstallerPath -Algorithm SHA256).Hash.ToLowerInvariant() -ceq $script:InstallerScriptHash) 'Extracted installer script matches the published original archive'
    Assert-True ((Get-FileHash -LiteralPath $script:Verifier -Algorithm SHA256).Hash.ToLowerInvariant() -ceq $script:VerifierHash) 'Extracted portable verifier matches the published original archive'
}

function New-TestDirectory {
    $parent = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\')
    $guid = [guid]::NewGuid().ToString('N')
    $name = $script:TemporaryDirectoryPrefix + $guid
    $path = Join-Path $parent $name
    Assert-NotReparse $path
    if (Test-Path -LiteralPath $path) { throw 'Generated temporary directory already exists' }
    [void][IO.Directory]::CreateDirectory($path)
    return [pscustomobject]@{ Parent=$parent; Guid=$guid; Name=$name; Path=$path }
}

function Assert-Sentinels {
    foreach ($sentinel in $script:Sentinels) {
        Assert-True (Test-Path -LiteralPath $sentinel.Path -PathType Leaf) 'Profile configuration sentinel remains present'
        Assert-True ((Get-Sha256 $sentinel.Path) -ceq $sentinel.Hash) 'Profile configuration sentinel bytes remain unchanged'
        Assert-True ((Get-Item -LiteralPath $sentinel.Path).LastWriteTimeUtc.Ticks -eq $sentinel.Modified) 'Profile configuration sentinel mtime remains unchanged'
        Assert-True (@(Get-PlainFiles (Split-Path -Parent $sentinel.Path)).Count -eq 1) 'Launch -VersionOnly creates no extra application profile files'
    }
}

function Invoke-Installer([string[]]$Arguments) {
    $hostExe = $script:PowerShellExe
    $childArgs = @('-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass','-File',$script:Installer) + $Arguments
    $envValues = @{
        LOCALAPPDATA=$script:Local
        APPDATA=$script:Roaming
        TEMP=$script:ChildTemp
        TMP=$script:ChildTemp
        PSModulePath=(Join-Path $PSHOME 'Modules')
    }
    $result = Invoke-Process $hostExe $childArgs $script:TestRoot $envValues 90000
    Assert-True ($result.ExitCode -eq 0) 'Published installer operation exits successfully'
    Assert-True ([string]::IsNullOrWhiteSpace($result.Stderr)) 'Successful published installer operation writes no stderr'
    $json = $result.Stdout | ConvertFrom-Json -ErrorAction Stop
    Assert-True ($json -is [pscustomobject] -and $json.Action -ceq $Arguments[0]) 'Installer response is one JSON object for the requested action'
    $script:InstallerCalls++
    Assert-Sentinels
    return $json
}

function Assert-InstalledVersions($Response, [string]$Active, [string[]]$Installed) {
    Assert-True ($Response.ActiveVersion -ceq $Active) 'Active version matches the requested stage'
    $actual = @($Response.InstalledVersions | Sort-Object)
    $expected = @($Installed | Sort-Object)
    Assert-True (($actual -join '|') -ceq ($expected -join '|')) 'Installed side-by-side version set is correct'
}

function Complete-Stage([string]$Name, [string]$Action, $MutationResponse, [string]$Active, [string[]]$Installed) {
    Assert-InstalledVersions $MutationResponse $Active $Installed
    $status = Invoke-Installer @('Status')
    Assert-InstalledVersions $status $Active $Installed
    $hashes = [ordered]@{}
    foreach ($version in $Installed) {
        $package = @($script:Packages | Where-Object { $_.Version -ceq $version })[0]
        $exe = Join-Path $script:InstallRoot ('versions\' + $version + '\HarborDock.exe')
        Assert-True (Test-Path -LiteralPath $exe -PathType Leaf) 'Expected installed executable exists'
        $hash = Get-Sha256 $exe
        Assert-True ($hash -ceq $package.ExeSHA256) 'Installed executable remains identical to its published original ZIP'
        $hashes[$version] = $hash
    }
    $actualDirs = @(Get-ChildItem -LiteralPath (Join-Path $script:InstallRoot 'versions') -Force | Select-Object -ExpandProperty Name | Sort-Object)
    Assert-True (($actualDirs -join '|') -ceq (@($Installed | Sort-Object) -join '|')) 'Only expected version directories remain after operation'
    $launch = Invoke-Installer @('Launch','-VersionOnly')
    Assert-True ($launch.ActiveVersion -ceq $Active -and $launch.Version -ceq ('HarborDesk Dock ' + $Active)) 'Actual Launch -VersionOnly reports the selected executable version'
    $script:Stages.Add([pscustomobject][ordered]@{
        stage=$Name
        action=$Action
        active_version=$status.ActiveVersion
        installed_versions=@($status.InstalledVersions)
        installed_exe_sha256=$hashes
        launch_version_only=$launch.Version
        configuration_sentinels_byte_identical=$true
        configuration_sentinels_mtime_unchanged=$true
    })
}

function Invoke-QAWorker {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $script:Phase = 'worker-input-verification'
    Assert-True ([Environment]::OSVersion.Platform -eq [PlatformID]::Win32NT) 'Host operating system is Windows'
    $script:Installer = (Resolve-Path -LiteralPath $Installer).ProviderPath
    $script:InstallerRoot = Get-FullPath (Resolve-Path -LiteralPath $InstallerRoot).ProviderPath
    $script:Verifier = Join-Path $script:InstallerRoot 'tools\verify-portable.ps1'
    $script:FirstZip = (Resolve-Path -LiteralPath $FirstZip).ProviderPath
    $script:FirstSums = (Resolve-Path -LiteralPath $FirstSums).ProviderPath
    $script:SecondZip = (Resolve-Path -LiteralPath $SecondZip).ProviderPath
    $script:SecondSums = (Resolve-Path -LiteralPath $SecondSums).ProviderPath
    $script:PowerShellExe = Join-Path $PSHOME $(if ($PSVersionTable.PSEdition -eq 'Core') {'pwsh.exe'} else {'powershell.exe'})
    $script:Test = New-TestDirectory
    $script:TestRoot = $script:Test.Path
    $created = $true
    $errorRecord = $null
    $summary = $null
    try {
        foreach ($directory in @('Local','Roaming','Temp','Work')) { [void][IO.Directory]::CreateDirectory((Join-Path $script:TestRoot $directory)) }
        $script:Local = Join-Path $script:TestRoot 'Local'
        $script:Roaming = Join-Path $script:TestRoot 'Roaming'
        $script:ChildTemp = Join-Path $script:TestRoot 'Temp'
        $work = Join-Path $script:TestRoot 'Work'
        Assert-True ((Get-FullPath $script:Local) -ine (Get-FullPath $env:LOCALAPPDATA)) 'Test LOCALAPPDATA is distinct from the caller profile'
        $script:InstallRoot = Join-Path $script:Local 'Programs\HarborDock'
        $script:Sentinels = @()
        foreach ($base in @($script:Local,$script:Roaming)) {
            $profile = Join-Path $base 'HarborDesk'
            [void][IO.Directory]::CreateDirectory($profile)
            $sentinelPath = Join-Path $profile 'install-pair-sentinel.json'
            [IO.File]::WriteAllText($sentinelPath, '{"fixture":"profile-preserve-v1"}', [Text.UTF8Encoding]::new($false))
            $script:Sentinels += [pscustomobject]@{ Path=$sentinelPath; Hash=(Get-Sha256 $sentinelPath); Modified=(Get-Item -LiteralPath $sentinelPath).LastWriteTimeUtc.Ticks }
        }
        $firstManifest = Read-PublishedManifest $script:FirstSums $script:FirstManifestHash
        $secondManifest = Read-PublishedManifest $script:SecondSums $script:SecondManifestHash
        Assert-True ($firstManifest.Version -ceq $script:FirstVersion -and $secondManifest.Version -ceq $script:SecondVersion) 'Manifest ZIP versions match versions parsed in the original package verifier'
        Assert-True ($script:FirstDistribution -ceq $firstManifest.Distribution -and $script:SecondDistribution -ceq $secondManifest.Distribution) 'Distribution metadata is taken from each authenticated publication manifest'
        Assert-ChildInputs $work $script:Installer $script:InstallerRoot $script:FirstZip $script:FirstSums $script:SecondZip $script:SecondSums $firstManifest.ZipSHA256 $secondManifest.ZipSHA256
        $script:Packages = @(
            [pscustomobject]@{ Version=$script:FirstVersion; ZipSHA256=$firstManifest.ZipSHA256; ExeSHA256=$script:FirstExeHash },
            [pscustomobject]@{ Version=$script:SecondVersion; ZipSHA256=$secondManifest.ZipSHA256; ExeSHA256=$script:SecondExeHash }
        )
        $script:Stages = [Collections.Generic.List[object]]::new()

        $script:Phase = 'status-empty'
        Assert-InstalledVersions (Invoke-Installer @('Status')) '' @()
        Assert-True (-not (Test-Path -LiteralPath $script:InstallRoot)) 'Empty status creates no managed install directory'

        $script:Phase = 'install-first-version'
        Complete-Stage $script:FirstVersion 'Install' (Invoke-Installer @('Install','-ZipPath',$script:FirstZip,'-ExpectedSHA256',$firstManifest.ZipSHA256)) $script:FirstVersion @($script:FirstVersion)

        $script:Phase = 'upgrade-second-version'
        Complete-Stage $script:SecondVersion 'Upgrade' (Invoke-Installer @('Upgrade','-ZipPath',$script:SecondZip,'-ExpectedSHA256',$secondManifest.ZipSHA256)) $script:SecondVersion @($script:FirstVersion,$script:SecondVersion)

        $script:Phase = 'rollback-first-version'
        Complete-Stage ('rollback-' + $script:FirstVersion) 'Rollback' (Invoke-Installer @('Rollback')) $script:FirstVersion @($script:FirstVersion,$script:SecondVersion)

        $script:Phase = 'return-second-version'
        Complete-Stage ('return-' + $script:SecondVersion) 'Rollback' (Invoke-Installer @('Rollback')) $script:SecondVersion @($script:FirstVersion,$script:SecondVersion)

        $script:Phase = 'uninstall-and-config-preservation'
        $removed = Invoke-Installer @('Uninstall')
        Assert-True ($removed.Removed -eq $true -and -not (Test-Path -LiteralPath $script:InstallRoot)) 'Uninstall removes only the managed installation tree'
        Assert-InstalledVersions (Invoke-Installer @('Status')) '' @()
        Assert-True (-not (Test-Path -LiteralPath $script:InstallRoot)) 'Post-uninstall status stays empty'
        $script:Stages.Add([pscustomobject][ordered]@{stage='uninstall';action='Uninstall';removed=$removed.Removed;install_tree_absent=$true;status_empty=$true;configuration_sentinels_byte_identical=$true;configuration_sentinels_mtime_unchanged=$true})

        $script:Phase = 'post-test-input-verification'
        Assert-ChildInputs $work $script:Installer $script:InstallerRoot $script:FirstZip $script:FirstSums $script:SecondZip $script:SecondSums $firstManifest.ZipSHA256 $secondManifest.ZipSHA256
        $summary = [ordered]@{
            edition=$PSVersionTable.PSEdition
            powershell_version=$PSVersionTable.PSVersion.ToString()
            os_version=[Environment]::OSVersion.Version.ToString()
            process_architecture=$(if ([Environment]::Is64BitProcess) {'x64'} else {'x86'})
            result='passed'
            assertions=$script:TestAssertions
            installer_commands=$script:InstallerCalls
            stages=@($script:Stages.ToArray())
            isolated_profile=$true
            local_and_roaming_sentinels_preserved=$true
            downloaded_inputs_unchanged=$true
            temporary_tree_removed=$false
        }
    } catch { $errorRecord = $_ }
    finally {
        if ($created) {
            try {
                Assert-CleanupTree $script:TestRoot $script:Test.Parent $script:Test.Name
                if ($null -ne $summary) { $summary.temporary_tree_removed = $true }
            } catch {
                if ($null -eq $errorRecord) { $errorRecord = $_; $script:Phase = 'worker-cleanup' }
                else { [Console]::Error.WriteLine('Worker cleanup also failed') }
            }
        }
    }
    if ($null -ne $errorRecord) {
        [Console]::Error.WriteLine(('FAILED stage={0}: {1}' -f $script:Phase,(Redact-LocalPaths ([string]$errorRecord.Exception.Message))))
        exit 1
    }
    if (-not $summary.temporary_tree_removed) { [Console]::Error.WriteLine('Worker temporary cleanup did not complete'); exit 1 }
    $summary.assertions = $script:TestAssertions
    $summary['elapsed_seconds'] = [math]::Round($watch.Elapsed.TotalSeconds, 3)
    $summary | ConvertTo-Json -Depth 12 -Compress
}

function Invoke-QAMaster {
    $script:Phase = 'initialize-master'
    if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) { throw 'Pair QA requires Windows' }
    $inputMode = Resolve-InputMode $script:InvocationParameters
    foreach ($hash in @($FirstManifestSHA256,$SecondManifestSHA256,$InstallerSHA256)) {
        if ($hash -cnotmatch '^[a-fA-F0-9]{64}$') { throw 'Every trust digest must be a full SHA256 value' }
    }
    Compare-ReleaseVersions '1.0.0-preview.1' '1.0.0-preview.2' # Validate the comparator before consuming external inputs.
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    $script:FirstManifestHash = $FirstManifestSHA256.ToLowerInvariant()
    $script:SecondManifestHash = $SecondManifestSHA256.ToLowerInvariant()
    $script:FirstCommit = $FirstCommit.ToLowerInvariant()
    $script:SecondCommit = $SecondCommit.ToLowerInvariant()
    $script:InstallerCommit = $InstallerCommit.ToLowerInvariant()
    $script:InstallerSHA256 = $InstallerSHA256.ToLowerInvariant()
    $script:ProxyUri = $ProxyUri
    $script:PowerShellExe = Join-Path $PSHOME $(if ($PSVersionTable.PSEdition -eq 'Core') {'pwsh.exe'} else {'powershell.exe'})
    $script:ThisScript = (Resolve-Path -LiteralPath $PSCommandPath).ProviderPath
    $toolHash = Get-Sha256 $script:ThisScript
    $localFingerprints = @()
    if ($inputMode -ceq 'local-verified-packages') {
        $script:Phase = 'authenticate-local-pair'
        $first = Read-LocalPortableInput $FirstZip $FirstZipSHA256 $FirstVersion
        $second = Read-LocalPortableInput $SecondZip $SecondZipSHA256 $SecondVersion
        $localFingerprints += Get-LocalFingerprint $FirstZip
        $localFingerprints += Get-LocalFingerprint $SecondZip
        $defaultReport = 'QA\user-install-pair-' + ($FirstVersion -split '\.')[-1] + '-' + ($SecondVersion -split '\.')[-1] + '.json'
    } else { $defaultReport = 'QA\user-install-pair-22-23.json' }
    if (-not [string]::IsNullOrWhiteSpace($InstallerZipPath)) {
        $localFingerprints += Get-LocalFingerprint $InstallerZipPath
        Assert-True ($localFingerprints[-1].Hash -ceq $script:InstallerSHA256) 'Local original installer archive matches the pinned published digest'
    }
    $report = Resolve-QaReportPath $(if ([string]::IsNullOrWhiteSpace($ReportPath)) { Join-Path $PSScriptRoot $defaultReport } else { $ReportPath })

    $script:MasterTemp = New-TestDirectory
    $masterCreated = $true
    $failure = $null
    $receipt = $null
    try {
        foreach ($name in @('download','installer')) { [void][IO.Directory]::CreateDirectory((Join-Path $script:MasterTemp.Path $name)) }
        $downloads = Join-Path $script:MasterTemp.Path 'download'
        $installerExtract = Join-Path $script:MasterTemp.Path 'installer'

        $script:Phase = 'authenticate-original-installer'
        $installerUrl = Get-RawUri $script:InstallerCommit $script:InstallerArchivePath
        $installerZip = Join-Path $downloads 'HarborDock-user-install-20.1.zip'
        if ([string]::IsNullOrWhiteSpace($InstallerZipPath)) { Download-Immutable $installerUrl $installerZip }
        else { Copy-VerifiedArtifact $InstallerZipPath $installerZip $script:InstallerSHA256 }
        Assert-True ((Get-Sha256 $installerZip) -ceq $script:InstallerSHA256) 'Fetched original installer ZIP matches the published trust digest'
        $toolHashes = Expand-VerifiedInstaller $installerZip $installerExtract
        $installerPath = Join-Path $installerExtract 'tools\user-install\HarborDock-UserInstall.ps1'

        $firstSums = Join-Path $downloads 'first-SHA256SUMS.txt'
        $secondSums = Join-Path $downloads 'second-SHA256SUMS.txt'
        if ($inputMode -ceq 'local-verified-packages') {
            $script:Phase = 'copy-authenticated-local-pair'
            $firstZip = Join-Path $downloads $first.Name
            $secondZip = Join-Path $downloads $second.Name
            Copy-VerifiedArtifact $localFingerprints[0].Path $firstZip $first.ZipSHA256
            Copy-VerifiedArtifact $localFingerprints[1].Path $secondZip $second.ZipSHA256
            $script:FirstManifestHash = Write-LocalTransportManifest $firstSums $first
            $script:SecondManifestHash = Write-LocalTransportManifest $secondSums $second
        } else {
            $script:Phase = 'download-release-one-manifest'
            $firstSumsUrl = Get-RawUri $script:FirstCommit 'SHA256SUMS.txt'
            Download-Immutable $firstSumsUrl $firstSums
            $first = Read-PublishedManifest $firstSums $script:FirstManifestHash
            $firstZip = Join-Path $downloads $first.Name
            Download-Immutable (Get-RawUri $script:FirstCommit $first.Name) $firstZip
            Assert-True ((Get-Sha256 $firstZip) -ceq $first.ZipSHA256) 'Downloaded first portable ZIP matches its pinned manifest'

            $script:Phase = 'download-release-two-manifest'
            $secondSumsUrl = Get-RawUri $script:SecondCommit 'SHA256SUMS.txt'
            Download-Immutable $secondSumsUrl $secondSums
            $second = Read-PublishedManifest $secondSums $script:SecondManifestHash
            Compare-ReleaseVersions $first.Version $second.Version
            $secondZip = Join-Path $downloads $second.Name
            Download-Immutable (Get-RawUri $script:SecondCommit $second.Name) $secondZip
            Assert-True ((Get-Sha256 $secondZip) -ceq $second.ZipSHA256) 'Downloaded second portable ZIP matches its pinned manifest'
        }
        $script:FirstVersion = $first.Version
        $script:FirstDistribution = $first.Distribution
        $script:SecondVersion = $second.Version
        $script:SecondDistribution = $second.Distribution
        Compare-ReleaseVersions $first.Version $second.Version

        $script:Phase = 'authenticate-both-portable-packages'
        $verifier = Join-Path $installerExtract 'tools\verify-portable.ps1'
        $script:Verifier = $verifier
        Assert-OriginalInstallerRoot $installerExtract $installerPath
        $firstRecord = @(Read-VerifiedPortable $firstZip $first $verifier)
        Assert-True ($firstRecord.Count -eq 1 -and $firstRecord[0].Version -ceq ('HarborDesk Dock ' + $first.Version) -and $firstRecord[0].ZipSHA256 -ceq $first.ZipSHA256) 'Published verifier reads the first release version and hashes from downloaded original ZIP'
        $secondRecord = @(Read-VerifiedPortable $secondZip $second $verifier)
        Assert-True ($secondRecord.Count -eq 1 -and $secondRecord[0].Version -ceq ('HarborDesk Dock ' + $second.Version) -and $secondRecord[0].ZipSHA256 -ceq $second.ZipSHA256) 'Published verifier reads the second release version and hashes from downloaded original ZIP'

        $hostCandidates = @()
        if ($Hosts -eq 'Both') {
            $desktop = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
            if (Test-Path -LiteralPath $desktop -PathType Leaf) { $hostCandidates += $desktop }
            $core = Join-Path $PSHOME 'pwsh.exe'
            if ($PSVersionTable.PSEdition -eq 'Core' -and (Test-Path -LiteralPath $core -PathType Leaf) -and -not ($hostCandidates -contains $core)) { $hostCandidates += $core }
            if ($PSVersionTable.PSEdition -ne 'Core') {
                $where = Get-Command pwsh.exe -ErrorAction SilentlyContinue
                if ($null -ne $where) { $hostCandidates += $where.Source }
            }
        } else { $hostCandidates = @($script:PowerShellExe) }
        $hostCandidates = @($hostCandidates | Select-Object -Unique)
        Assert-True ($hostCandidates.Count -eq $(if ($Hosts -eq 'Both') {2} else {1})) 'Requested PowerShell 5.1 and pwsh hosts are both available'

        $script:Phase = 'dual-host-install-upgrade-rollback'
        $hostReports = @()
        foreach ($hostExe in $hostCandidates) {
            $hostReports += Invoke-Worker $hostExe $script:MasterTemp.Path $installerPath $installerExtract $first $firstSums $firstZip $second $secondSums $secondZip
        }
        Assert-True (@($hostReports | Where-Object { $_.result -ceq 'passed' }).Count -eq $hostCandidates.Count) 'Every requested host completed the real package upgrade flow'
        Assert-True (@($hostReports | Where-Object { $_.temporary_tree_removed -eq $true }).Count -eq $hostCandidates.Count) 'Every host removed its own isolated temporary profile'
        Assert-True (($hostReports | ForEach-Object { $_.stages.Count } | Measure-Object -Sum).Sum -eq 5 * $hostCandidates.Count) 'Every host completed install, upgrade, rollback, return and uninstall'

        $script:Phase = 'post-download-integrity'
        Assert-True ((Get-Sha256 $script:ThisScript) -ceq $toolHash) 'QA entry script remains unchanged throughout both host runs'
        Assert-True ((Get-Sha256 $installerZip) -ceq $script:InstallerSHA256) 'Downloaded installer package remains unchanged'
        Assert-True ((Get-Sha256 $firstZip) -ceq $first.ZipSHA256) 'Downloaded first portable package remains unchanged'
        Assert-True ((Get-Sha256 $secondZip) -ceq $second.ZipSHA256) 'Downloaded second portable package remains unchanged'
        foreach ($relative in $toolHashes.Keys) {
            $path = Join-Path $installerExtract ($relative.Replace('/','\'))
            Assert-True ((Get-Sha256 $path) -ceq $toolHashes[$relative]) 'Extracted original installer files remain unchanged'
        }
        foreach ($fingerprint in $localFingerprints) { Assert-LocalFingerprint $fingerprint }

        $script:Phase = 'summarize-verified-download-pair'
        $isTwentyThreePair = $first.Version -ceq '0.6.0-preview.22' -and
            $second.Version -ceq '0.6.0-preview.23'
        $twentyThreeComplete = $isTwentyThreePair -and $hostReports.Count -eq 2
        $sourceCheck = [ordered]@{
            input_mode=$inputMode
            original_installer_commit=$script:InstallerCommit
            original_installer_url=$installerUrl
            original_installer_sha256=$script:InstallerSHA256
            original_installer_downloaded=[string]::IsNullOrWhiteSpace($InstallerZipPath)
            raw_artifact_downloads=($inputMode -ceq 'immutable-downloads')
            bundled_verifier_read_versions_and_original_exe_hashes=$true
            files_rechecked_unchanged_after_two_host_tests=$true
        }
        if ($inputMode -ceq 'local-verified-packages') {
            $sourceCheck['first_expected_version'] = $first.Version
            $sourceCheck['first_trusted_zip_sha256'] = $first.ZipSHA256
            $sourceCheck['second_expected_version'] = $second.Version
            $sourceCheck['second_trusted_zip_sha256'] = $second.ZipSHA256
            $sourceCheck['generated_first_transport_manifest_sha256'] = $script:FirstManifestHash
            $sourceCheck['generated_second_transport_manifest_sha256'] = $script:SecondManifestHash
            $sourceCheck['local_original_bytes_and_mtime_unchanged'] = $true
        } else {
            $sourceCheck['first_commit'] = $script:FirstCommit
            $sourceCheck['first_manifest_sha256'] = $script:FirstManifestHash
            $sourceCheck['first_manifest_url'] = $firstSumsUrl
            $sourceCheck['second_commit'] = $script:SecondCommit
            $sourceCheck['second_manifest_sha256'] = $script:SecondManifestHash
            $sourceCheck['second_manifest_url'] = $secondSumsUrl
            $sourceCheck['package_hashes_matched_fixed_manifests'] = $true
        }
        $receipt = [ordered]@{
            schema_version=3
            result='passed'
            recorded_utc=[DateTime]::UtcNow.ToString('o')
            scope=($inputMode + ' per-user-install upgrade rollback uninstall')
            requested_hosts=$Hosts
            qa_tool_sha256=$toolHash
            failures=@()
            source_check=$sourceCheck
            portable_pair=@(
                [ordered]@{version=$first.Version;distribution=$first.Distribution;archive=$first.Name;zip_sha256=$first.ZipSHA256;exe_sha256=$firstRecord[0].ExeSHA256},
                [ordered]@{version=$second.Version;distribution=$second.Distribution;archive=$second.Name;zip_sha256=$second.ZipSHA256;exe_sha256=$secondRecord[0].ExeSHA256}
            )
            sequence=@('install-first-and-Launch-VersionOnly','side-by-side-upgrade-second-and-Launch-VersionOnly','rollback-first-and-Launch-VersionOnly','rollback-return-second-and-Launch-VersionOnly','uninstall-check-empty-status-preserve-config')
            hosts=$hostReports
            pair_acceptance=[ordered]@{
                first_version=$first.Version
                second_version=$second.Version
                adjacent_previews_same_core=$true
                counted_complete=($hostReports.Count -eq 2)
                trust_basis=$(if ($inputMode -ceq 'immutable-downloads') {'anonymous downloads at the operator-selected immutable Git commits'} else {'operator-supplied local original ZIPs, explicit trusted SHA256 values and expected versions'})
            }
            preview23_acceptance=[ordered]@{
                included_in_pair=$isTwentyThreePair
                counted_complete=$twentyThreeComplete
                publication_evidence=$(if ($inputMode -ceq 'immutable-downloads') {'anonymous downloads at the operator-selected immutable Git commits'} else {'local originals verified against explicit operator trust inputs; no new portable download'})
                distribution=$second.Distribution
                status=$(if ($twentyThreeComplete) {'The exact .22/.23 publicly downloadable pair passed both hosts.'} else {'This run does not count .22/.23 dual-host acceptance complete.'})
            }
            constraints=[ordered]@{
                active_desktop_ui_launched=$false
                isolated_localappdata_and_appdata_per_host=$true
                caller_installation_modified=$false
                win11_acceptance=$false
                git_index_modified=$false
                committed=$false
            }
            totals=[ordered]@{
                host_count=$hostReports.Count
                hosts_completed=$hostReports.Count
                hosts_failed=0
                assertions_passed=[int](($hostReports | Measure-Object -Property assertions -Sum).Sum)
                installer_commands_succeeded=[int](($hostReports | Measure-Object -Property installer_commands -Sum).Sum)
                actual_version_only_checks=[int](($hostReports | ForEach-Object { $_.stages | Where-Object { $_.PSObject.Properties['launch_version_only'] } | Measure-Object } | Measure-Object -Property Count -Sum).Sum)
                stages_passed=[int](($hostReports | ForEach-Object { $_.stages.Count } | Measure-Object -Sum).Sum)
            }
            cleanup_completed=$false
        }
    } catch { $failure = $_ }
    finally {
        if ($masterCreated) {
            try {
                Assert-CleanupTree $script:MasterTemp.Path $script:MasterTemp.Parent $script:MasterTemp.Name
                if ($null -ne $receipt) { $receipt.cleanup_completed = $true }
            } catch {
                if ($null -eq $failure) { $failure = $_; $script:Phase = 'master-cleanup' }
                else { [Console]::Error.WriteLine('Master cleanup also failed') }
            }
        }
    }
    if ($null -ne $failure) {
        [Console]::Error.WriteLine(('FAILED stage={0}: {1}' -f $script:Phase,(Redact-LocalPaths ([string]$failure.Exception.Message))))
        exit 1
    }
    if (-not $receipt.cleanup_completed) { [Console]::Error.WriteLine('Master temporary cleanup did not complete'); exit 1 }
    $json = Write-QaReport $report $receipt
    [Console]::Error.WriteLine('QA_REPORT=QA/' + [IO.Path]::GetFileName($report))
    [Console]::Out.WriteLine($json)
}

if ($LibraryOnly) { return }

$script:FirstCommit = $FirstCommit.ToLowerInvariant()
$script:SecondCommit = $SecondCommit.ToLowerInvariant()
$script:InstallerCommit = $InstallerCommit.ToLowerInvariant()
$script:FirstManifestHash = $FirstManifestSHA256.ToLowerInvariant()
$script:SecondManifestHash = $SecondManifestSHA256.ToLowerInvariant()
$script:InstallerSHA256 = $InstallerSHA256.ToLowerInvariant()
$script:ThisScript = $PSCommandPath
$script:Phase = 'entry'
$script:ProxyUri = $ProxyUri

if ($Worker) {
    [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
    if (@($Installer,$InstallerRoot,$FirstZip,$FirstSums,$FirstZipSHA256,$FirstVersion,$SecondZip,$SecondSums,$SecondZipSHA256,$SecondVersion | Where-Object { [string]::IsNullOrWhiteSpace([string]$_) }).Count -gt 0) {
        [Console]::Error.WriteLine('Worker inputs are incomplete')
        exit 2
    }
    try {
        Add-Type -AssemblyName System.IO.Compression
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        $script:FirstDistribution = ([regex]::Match((Split-Path -Leaf $FirstZip),'windows-x64-(candidate|public)\.zip$')).Groups[1].Value
        $script:SecondDistribution = ([regex]::Match((Split-Path -Leaf $SecondZip),'windows-x64-(candidate|public)\.zip$')).Groups[1].Value
        $script:FirstExeHash = ''
        $script:SecondExeHash = ''
        $script:InstallerScriptHash = $script:InstallerFiles['tools/user-install/HarborDock-UserInstall.ps1']
        $script:VerifierHash = $script:InstallerFiles['tools/verify-portable.ps1']
        $script:Phase = 'worker-authentication'
        Assert-OriginalInstallerRoot $InstallerRoot $Installer
        $firstManifest = Read-PublishedManifest $FirstSums $script:FirstManifestHash
        $secondManifest = Read-PublishedManifest $SecondSums $script:SecondManifestHash
        Assert-True ($firstManifest.ZipSHA256 -ceq $FirstZipSHA256 -and $secondManifest.ZipSHA256 -ceq $SecondZipSHA256) 'Worker inputs use the original manifest trust digests'
        $encoding = [Text.UTF8Encoding]::new($false,$true)
        foreach ($descriptor in @(@{path=$FirstSums;wanted=$FirstZipSHA256;name=(Split-Path -Leaf $FirstZip)},@{path=$SecondSums;wanted=$SecondZipSHA256;name=(Split-Path -Leaf $SecondZip)})) {
            $manifest = $encoding.GetString([IO.File]::ReadAllBytes($descriptor.path))
            $found = @($manifest -split '\r?\n' | Where-Object { $_ -ceq ($descriptor.wanted.ToLowerInvariant() + '  ' + $descriptor.name) })
            Assert-True ($found.Count -eq 1) 'Worker manifest matches the actual downloaded ZIP name and digest'
        }
        $firstNameVersion = [regex]::Match((Split-Path -Leaf $FirstZip),'^HarborDock-(\d+\.\d+\.\d+-preview\.\d+)-windows-x64-(candidate|public)\.zip$').Groups[1].Value
        $secondNameVersion = [regex]::Match((Split-Path -Leaf $SecondZip),'^HarborDock-(\d+\.\d+\.\d+-preview\.\d+)-windows-x64-(candidate|public)\.zip$').Groups[1].Value
        Assert-True ($firstNameVersion -ceq $script:FirstVersion -and $secondNameVersion -ceq $script:SecondVersion) 'Portable ZIP names match the explicit expected versions passed to workers'
        Compare-ReleaseVersions $script:FirstVersion $script:SecondVersion
        $firstVerified = @(Read-VerifiedPortable $FirstZip $firstManifest (Join-Path $InstallerRoot 'tools\verify-portable.ps1'))
        $secondVerified = @(Read-VerifiedPortable $SecondZip $secondManifest (Join-Path $InstallerRoot 'tools\verify-portable.ps1'))
        Assert-True ($firstVerified.Count -eq 1 -and $firstVerified[0].Version -ceq ('HarborDesk Dock ' + $script:FirstVersion)) 'Bundled verifier derives the first version from its actual ZIP bytes'
        Assert-True ($secondVerified.Count -eq 1 -and $secondVerified[0].Version -ceq ('HarborDesk Dock ' + $script:SecondVersion)) 'Bundled verifier derives the second version from its actual ZIP bytes'
        $script:FirstExeHash = $firstVerified[0].ExeSHA256
        $script:SecondExeHash = $secondVerified[0].ExeSHA256
        Invoke-QAWorker
    } catch {
        $line = $_.InvocationInfo.ScriptLineNumber
        [Console]::Error.WriteLine(('FAILED stage={0} line={1} type={2} id={3}: {4}' -f $script:Phase,$line,$_.Exception.GetType().FullName,$_.FullyQualifiedErrorId,(Redact-LocalPaths ([string]$_.Exception.Message))))
        exit 1
    }
} else {
    try {
        Add-Type -AssemblyName System.IO.Compression
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        Invoke-QAMaster
    } catch {
        [Console]::Error.WriteLine(('FAILED stage={0}: {1}' -f $script:Phase,(Redact-LocalPaths ([string]$_.Exception.Message))))
        exit 1
    }
}
