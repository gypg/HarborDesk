#requires -Version 5.1
[CmdletBinding()]
param(
    [string]$ReportPath,
    [string]$FirstZip,
    [string]$FirstZipSHA256,
    [string]$FirstVersion,
    [string]$SecondZip,
    [string]$SecondZipSHA256,
    [string]$SecondVersion,
    [string]$InstallerZipPath
)

Set-StrictMode -Version 3.0
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$OutputEncoding = [Text.UTF8Encoding]::new($false)
[Console]::OutputEncoding = $OutputEncoding
$guardReport = $ReportPath
$guardRealInputs = [ordered]@{}
foreach ($name in @('FirstZip','FirstZipSHA256','FirstVersion','SecondZip','SecondZipSHA256','SecondVersion','InstallerZipPath')) {
    if ($PSBoundParameters.ContainsKey($name)) { $guardRealInputs[$name] = $PSBoundParameters[$name] }
}
. (Join-Path $PSScriptRoot 'Invoke-UserInstallPairQa.ps1') -LibraryOnly
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem

$script:Cases = [Collections.Generic.List[object]]::new()
$test = New-TestDirectory
$script:FixtureRoot = $test.Path
$realQaRoot = $script:QaRoot
$script:QaRoot = Join-Path $test.Path 'reports'
$junction = $null
$cleanupCompleted = $false

function Check([bool]$Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}

function Case([string]$Name, [scriptblock]$Body) {
    try {
        & $Body
        $script:Cases.Add([pscustomobject]@{name=$Name;result='passed'})
    } catch {
        $script:Cases.Add([pscustomobject]@{name=$Name;result='failed';error=(Redact-LocalPaths $_.Exception.Message)})
    }
}

function Rejects([scriptblock]$Body, [string]$ExpectedReason) {
    $caught = $false
    try { $null = & $Body }
    catch {
        $caught = $true
        Check ($_.Exception.Message -like ('*' + $ExpectedReason + '*')) ('Wrong refusal: ' + (Redact-LocalPaths $_.Exception.Message))
    }
    Check $caught 'Invalid input was unexpectedly accepted'
}

function Rejects-ExistingFile([scriptblock]$Body) {
    $failure = $null
    try { $null = & $Body } catch { $failure = $_.Exception }
    Check ($null -ne $failure) 'An existing file was unexpectedly overwritten'
    while ($null -ne $failure -and $failure -isnot [IO.IOException]) { $failure = $failure.InnerException }
    Check ($null -ne $failure -and ($failure.HResult -band 0xffff) -in @(80,183)) 'Refusal was not a file-exists IOException'
}

function Manifest([string]$Contents) {
    $path = Join-Path $script:FixtureRoot ([guid]::NewGuid().ToString('N') + '-SHA256SUMS.txt')
    [IO.File]::WriteAllText($path, $Contents, [Text.UTF8Encoding]::new($false, $true))
    return $path
}

function FixtureZip([string[]]$Names, [int]$Attributes = 0) {
    $path = Join-Path $script:FixtureRoot ([guid]::NewGuid().ToString('N') + '.zip')
    $stream = [IO.File]::Open($path, [IO.FileMode]::CreateNew)
    try {
        $zip = [IO.Compression.ZipArchive]::new($stream, [IO.Compression.ZipArchiveMode]::Create, $true)
        try {
            foreach ($name in $Names) {
                $entry = $zip.CreateEntry($name)
                $entry.ExternalAttributes = $Attributes
                $data = [Text.Encoding]::UTF8.GetBytes('fixture')
                $output = $entry.Open()
                try { $output.Write($data, 0, $data.Length) } finally { $output.Dispose() }
            }
        } finally { $zip.Dispose() }
    } finally { $stream.Dispose() }
    return $path
}

try {
    $sha = 'a' * 64
    $portable = 'HarborDock-0.6.0-preview.23-windows-x64-candidate.zip'
    $line = $sha + '  ' + $portable + "`n"
    Case 'valid-original-manifest-derives-version-and-digest' {
        $path = Manifest (($sha + '  HarborDock-0.6.0-preview.23-source-candidate.zip' + "`n") + $line)
        $result = Read-PublishedManifest $path (Get-Sha256 $path)
        Check ($result.Version -ceq '0.6.0-preview.23' -and $result.Distribution -ceq 'candidate' -and
            $result.ZipSHA256 -ceq $sha -and $result.Lines -eq 2) 'Manifest parser lost version, distribution or digest'
    }
    Case 'future-version-is-derived-without-hardcoding' {
        $path = Manifest ($line.Replace('preview.23', 'preview.24').Replace('-candidate.zip', '-public.zip'))
        $result = Read-PublishedManifest $path (Get-Sha256 $path)
        Check ($result.Version -ceq '0.6.0-preview.24' -and $result.Distribution -ceq 'public') 'Future version was not derived'
    }
    Case 'wrong-trusted-manifest-digest-is-rejected' {
        $path = Manifest $line
        Rejects { Read-PublishedManifest $path ('0' * 64) } 'Pinned publication SHA256SUMS bytes match'
    }
    Case 'changed-manifest-does-not-reset-trust' {
        $path = Manifest $line
        $expected = Get-Sha256 $path
        [IO.File]::AppendAllText($path, "`n")
        Rejects { Read-PublishedManifest $path $expected } 'Pinned publication SHA256SUMS bytes match'
    }
    Case 'duplicate-manifest-name-is-rejected' {
        $path = Manifest ($line + $line)
        Rejects { Read-PublishedManifest $path (Get-Sha256 $path) } 'duplicate or unsafe name'
    }
    Case 'case-alias-manifest-name-is-rejected' {
        $path = Manifest ($line + $line.ToUpperInvariant())
        Rejects { Read-PublishedManifest $path (Get-Sha256 $path) } 'duplicate or unsafe name'
    }
    Case 'malformed-checksum-is-rejected' {
        $path = Manifest ('x' + $line.Substring(1))
        Rejects { Read-PublishedManifest $path (Get-Sha256 $path) } 'syntax is invalid'
    }
    Case 'unsafe-manifest-path-is-rejected' {
        $path = Manifest ($sha + '  ../' + $portable)
        Rejects { Read-PublishedManifest $path (Get-Sha256 $path) } 'syntax is invalid'
    }
    Case 'missing-portable-is-rejected' {
        $path = Manifest ($sha + '  source.zip')
        Rejects { Read-PublishedManifest $path (Get-Sha256 $path) } 'exactly one Windows x64 portable'
    }
    Case 'two-portable-versions-are-rejected' {
        $path = Manifest ($line + $line.Replace('preview.23', 'preview.24'))
        Rejects { Read-PublishedManifest $path (Get-Sha256 $path) } 'exactly one Windows x64 portable'
    }
    Case 'numeric-preview-order-handles-nine-to-ten' { Compare-ReleaseVersions '0.6.0-preview.9' '0.6.0-preview.10' }
    Case 'same-version-is-rejected' { Rejects { Compare-ReleaseVersions '0.6.0-preview.23' '0.6.0-preview.23' } 'must be newer' }
    Case 'downgrade-pair-is-rejected' { Rejects { Compare-ReleaseVersions '0.6.0-preview.23' '0.6.0-preview.22' } 'must be newer' }
    Case 'unparseable-version-is-rejected' { Rejects { Compare-ReleaseVersions '0.6.0-preview.22' 'preview.23' } 'outside the supported' }
    Case 'non-adjacent-preview-pair-is-rejected' { Rejects { Compare-ReleaseVersions '0.6.0-preview.23' '0.6.0-preview.25' } 'adjacent previews of the same core' }
    Case 'different-core-pair-is-rejected' { Rejects { Compare-ReleaseVersions '0.6.0-preview.23' '0.7.0-preview.24' } 'adjacent previews of the same core' }
    Case 'version-alias-with-leading-zero-is-rejected' { Rejects { Compare-ReleaseVersions '0.6.0-preview.023' '0.6.0-preview.24' } 'outside the supported' }
    Case 'no-local-input-preserves-historical-download-mode' {
        Check ((Resolve-InputMode @{}) -ceq 'immutable-downloads') 'Historical default mode changed'
        Check ($FirstCommit -ceq '6419d504b35b29c879a1c8a42dbaa368404c1b51' -and
            $SecondCommit -ceq '00e14e01d7226a70e555e7d7cbd01bccfed8805e' -and
            $FirstManifestSHA256 -ceq '81921b689bf288ce0628a5dd899640c994767902b99aa004e429fc604b57d074' -and
            $SecondManifestSHA256 -ceq 'e40d5eb0cfe93d160b136796584e15f1285025e5f20d0733e20d78e2386644c1') 'Historical .22/.23 trust defaults changed'
    }
    $localArguments = @{
        FirstZip='first.zip';FirstZipSHA256=('a' * 64);FirstVersion='0.6.0-preview.23'
        SecondZip='second.zip';SecondZipSHA256=('b' * 64);SecondVersion='0.6.0-preview.24'
    }
    Case 'complete-local-parameter-group-selects-local-mode' {
        Check ((Resolve-InputMode $localArguments) -ceq 'local-verified-packages') 'Complete local inputs did not select local mode'
    }
    foreach ($name in @('FirstZip','FirstZipSHA256','FirstVersion','SecondZip','SecondZipSHA256','SecondVersion')) {
        $missingName = $name
        Case ('local-pair-rejects-missing-' + $missingName) {
            $incomplete = $localArguments.Clone()
            $incomplete.Remove($missingName)
            Rejects { Resolve-InputMode $incomplete } ('missing ' + $missingName)
        }
    }
    foreach ($name in @('FirstZipSHA256','SecondZipSHA256')) {
        $hashName = $name
        Case ('local-pair-rejects-empty-' + $hashName) {
            $invalid = $localArguments.Clone()
            $invalid[$hashName] = ' '
            Rejects { Resolve-InputMode $invalid } ('missing ' + $hashName)
        }
        Case ('local-pair-rejects-malformed-' + $hashName) {
            $invalid = $localArguments.Clone()
            $invalid[$hashName] = 'wrong-hash'
            Rejects { Resolve-InputMode $invalid } 'full trusted SHA256'
        }
    }
    Case 'local-pair-rejects-ignored-download-trust-parameters' {
        $invalid = $localArguments.Clone()
        $invalid['FirstCommit'] = '0' * 40
        Rejects { Resolve-InputMode $invalid } 'cannot be mixed'
    }
    Case 'master-rejects-internal-worker-parameters' { Rejects { Resolve-InputMode @{FirstSums='fixture.txt'} } 'internal worker inputs' }
    $localFixture = Join-Path $test.Path 'HarborDock-0.6.0-preview.24-windows-x64-candidate.zip'
    [IO.File]::WriteAllText($localFixture, 'preflight-fixture-only')
    $localHash = Get-Sha256 $localFixture
    Case 'local-preflight-preserves-explicit-trust-and-version' {
        $descriptor = Read-LocalPortableInput $localFixture $localHash.ToUpperInvariant() '0.6.0-preview.24'
        Check ($descriptor.Version -ceq '0.6.0-preview.24' -and $descriptor.ZipSHA256 -ceq $localHash -and $descriptor.Distribution -ceq 'candidate') 'Local input changed explicit trust or version'
    }
    Case 'local-preflight-rejects-wrong-trust-without-resetting-it' {
        Rejects { Read-LocalPortableInput $localFixture ('0' * 64) '0.6.0-preview.24' } 'explicit trusted SHA256'
    }
    Case 'local-preflight-rejects-wrong-expected-version' {
        Rejects { Read-LocalPortableInput $localFixture $localHash '0.6.0-preview.25' } 'explicit expected version'
    }
    Case 'local-preflight-rejects-missing-archive' {
        Rejects { Read-LocalPortableInput (Join-Path $test.Path 'missing.zip') $localHash '0.6.0-preview.24' } 'does not exist'
    }
    Case 'local-transport-manifest-retains-the-caller-digest' {
        $descriptor = Read-LocalPortableInput $localFixture $localHash '0.6.0-preview.24'
        $path = Join-Path $test.Path 'local-transport.txt'
        $digest = Write-LocalTransportManifest $path $descriptor
        $parsed = Read-PublishedManifest $path $digest
        Check ($parsed.ZipSHA256 -ceq $localHash -and $parsed.Version -ceq $descriptor.Version) 'Worker transport changed explicit trust inputs'
    }
    Case 'local-copy-is-identical-and-does-not-write-original' {
        $before = Get-LocalFingerprint $localFixture
        $copy = Join-Path $test.Path 'local-copy.zip'
        Copy-VerifiedArtifact $localFixture $copy $localHash
        Check ((Get-Sha256 $copy) -ceq $localHash) 'Copy bytes changed'
        Assert-LocalFingerprint $before
        Rejects-ExistingFile { Copy-VerifiedArtifact $localFixture $copy $localHash }
        Check ((Get-Sha256 $copy) -ceq $localHash) 'Refused overwrite changed the existing copy'
    }
    Case 'local-copy-rejects-wrong-trust-before-creating-output' {
        $copy = Join-Path $test.Path 'refused-local-copy.zip'
        Rejects { Copy-VerifiedArtifact $localFixture $copy ('0' * 64) } 'trusted digest before copying'
        Check (-not (Test-Path -LiteralPath $copy)) 'Wrong trusted hash created a copy'
    }
    Case 'original-byte-change-is-detected-even-with-restored-mtime' {
        $before = Get-LocalFingerprint $localFixture
        [IO.File]::WriteAllText($localFixture, 'changed-original')
        [IO.File]::SetLastWriteTimeUtc($localFixture, [DateTime]::new($before.Modified,[DateTimeKind]::Utc))
        Rejects { Assert-LocalFingerprint $before } 'bytes and modification time remain unchanged'
    }
    Case 'original-mtime-change-is-detected-even-with-same-bytes' {
        $before = Get-LocalFingerprint $localFixture
        [IO.File]::SetLastWriteTimeUtc($localFixture, [DateTime]::new($before.Modified,[DateTimeKind]::Utc).AddMinutes(-1))
        Rejects { Assert-LocalFingerprint $before } 'bytes and modification time remain unchanged'
    }
    Case 'fixed-raw-url-contains-full-commit' {
        $commit = '00e14e01d7226a70e555e7d7cbd01bccfed8805e'
        Check ((Get-RawUri $commit 'SHA256SUMS.txt') -ceq "https://raw.githubusercontent.com/gypg/HarborDesk/$commit/SHA256SUMS.txt") 'Raw URI is not immutable'
    }
    Case 'mutable-source-ref-is-rejected' { Rejects { Get-RawUri 'main' 'SHA256SUMS.txt' } 'full 40-character hash' }
    Case 'http-download-is-rejected-before-network' { Rejects { Download-Immutable 'http://raw.githubusercontent.com/test.zip' '' } 'Only fixed HTTPS' }
    Case 'foreign-download-host-is-rejected-before-network' { Rejects { Download-Immutable 'https://example.com/test.zip' '' } 'Only fixed HTTPS' }
    foreach ($name in @('missing','extra','duplicate','unsafe','symlink','tampered')) {
        $caseName = $name
        Case ('installer-' + $caseName + '-member-is-rejected-before-execution') {
            $members = switch ($caseName) {
                'missing' { @('LICENSE') }
                'extra' { @('unexpected.ps1') }
                'duplicate' { @('LICENSE','LICENSE') }
                'unsafe' { @('../outside.ps1') }
                'symlink' { @('LICENSE') }
                'tampered' { @($script:InstallerFiles.Keys) }
            }
            $attributes = if ($caseName -eq 'symlink') { -1610612736 } else { 0 }
            $zip = FixtureZip $members $attributes
            $out = Join-Path $test.Path ('extract-' + $caseName)
            $reason = switch ($caseName) {
                'missing' { 'exactly the seven pinned files' }
                'extra' { 'unrecognized file member' }
                'duplicate' { 'duplicate member path' }
                'unsafe' { 'unsafe member path' }
                'symlink' { 'reparse or non-regular' }
                'tampered' { 'pinned SHA256' }
            }
            Rejects { Expand-VerifiedInstaller $zip $out } $reason
            Check (-not (Test-Path -LiteralPath $out)) 'Invalid installer extracted files before refusal'
        }
    }
    Case 'spoofed-portable-verifier-is-not-executed' {
        $path = Join-Path $test.Path $portable
        [IO.File]::WriteAllText($path, 'not-a-zip')
        $marker = Join-Path $test.Path 'executed.txt'
        $spoof = Join-Path $test.Path 'spoof.ps1'
        [IO.File]::WriteAllText($spoof, "[IO.File]::WriteAllText('" + $marker.Replace("'", "''") + "', 'executed')")
        $manifest = [pscustomobject]@{ Name=$portable;ZipSHA256=(Get-Sha256 $path) }
        Rejects { Read-VerifiedPortable $path $manifest $spoof } 'authenticated before execution'
        Check (-not (Test-Path -LiteralPath $marker)) 'Spoofed verifier was executed'
    }
    Case 'changed-portable-is-rejected-before-verifier' {
        $path = Join-Path $test.Path $portable
        $manifest = [pscustomobject]@{ Name=$portable;ZipSHA256=('b' * 64) }
        Rejects { Read-VerifiedPortable $path $manifest '' } 'bytes agree with the checksum manifest'
    }
    Case 'report-outside-owned-directory-is-rejected' {
        Rejects { Resolve-QaReportPath (Join-Path $test.Path 'outside.json') } 'inside tools/user-install-qa'
    }
    Case 'utf8-report-preserves-chinese-text' {
        $path = Join-Path $script:QaRoot 'utf8.json'
        $text = -join [char[]](0x914D,0x7F6E,0x4FDD,0x7559)
        $json = Write-QaReport $path ([ordered]@{result='passed';message=$text})
        $decoded = [Text.UTF8Encoding]::new($false, $true).GetString([IO.File]::ReadAllBytes($path)) | ConvertFrom-Json
        Check ($decoded.message -ceq $text -and ($json | ConvertFrom-Json).result -ceq 'passed') 'UTF-8 report was corrupted'
    }
    Case 'existing-report-is-preserved' {
        $path = Join-Path $script:QaRoot 'utf8.json'
        $before = Get-Sha256 $path
        Rejects { Write-QaReport $path ([ordered]@{result='changed'}) } 'overwrite an existing'
        Check ((Get-Sha256 $path) -ceq $before) 'Existing report was overwritten'
    }
    Case 'private-path-in-report-is-rejected' {
        $path = Join-Path $script:QaRoot 'private.json'
        Rejects { Write-QaReport $path ([ordered]@{input_path=$test.Path}) } 'must not contain local paths'
        Check (-not (Test-Path -LiteralPath $path)) 'Private path was written to a report'
    }
    Case 'public-download-url-is-preserved-with-short-name-overlap' {
        $path = Join-Path $script:QaRoot 'public-url.json'
        $url = 'https://raw.githubusercontent.com/gypg/HarborDesk/00e14e01d7226a70e555e7d7cbd01bccfed8805e/SHA256SUMS.txt'
        $json = Write-QaReport $path ([ordered]@{source_url=$url})
        Check (($json | ConvertFrom-Json).source_url -ceq $url) 'Public download evidence was rejected or changed'
    }
    Case 'identity-fields-in-nested-report-are-rejected' {
        $path = Join-Path $script:QaRoot 'identity.json'
        Rejects { Write-QaReport $path ([ordered]@{nested=@([ordered]@{username='fixture-user'})}) } 'local identity fields'
        Check (-not (Test-Path -LiteralPath $path)) 'An identity field was written to a report'
    }
    Case 'unc-path-in-nested-report-is-rejected' {
        $path = Join-Path $script:QaRoot 'unc.json'
        Rejects { Write-QaReport $path ([ordered]@{nested=@([ordered]@{value='\\fixture-server\share\artifact.zip'})}) } 'must not contain local paths'
        Check (-not (Test-Path -LiteralPath $path)) 'A UNC path was written to a report'
    }
    Case 'forward-slash-local-path-is-rejected' {
        $path = Join-Path $script:QaRoot 'forward-slash.json'
        Rejects { Write-QaReport $path ([ordered]@{value='C:/fixture/artifact.zip'}) } 'must not contain local paths'
        Check (-not (Test-Path -LiteralPath $path)) 'A local path was written to a report'
    }
    Case 'cleanup-refuses-wrong-guid-and-preserves-target' {
        $sentinel = Join-Path $test.Path 'keep.txt'
        [IO.File]::WriteAllText($sentinel, 'preserve')
        Rejects { Assert-CleanupTree $test.Path $test.Parent ($test.Name + 'x') } 'this run GUID'
        Check (Test-Path -LiteralPath $sentinel) 'Refused cleanup deleted the target'
    }
    Case 'report-and-cleanup-refuse-junction-without-following-it' {
        $target = Join-Path $test.Path 'junction-target'
        [void][IO.Directory]::CreateDirectory($target)
        $keep = Join-Path $target 'keep.txt'
        [IO.File]::WriteAllText($keep, 'target-preserved')
        $junction = Join-Path $script:QaRoot 'junction'
        $null = New-Item -ItemType Junction -Path $junction -Target $target
        try {
            Rejects { Resolve-QaReportPath (Join-Path $junction 'outside.json') } 'reparse point'
            Rejects { Read-LocalPortableInput (Join-Path $junction 'HarborDock-0.6.0-preview.24-windows-x64-candidate.zip') ('0' * 64) '0.6.0-preview.24' } 'reparse point'
            Rejects { Assert-CleanupTree $test.Path $test.Parent $test.Name } 'reparse point'
            Check (([IO.File]::ReadAllText($keep)) -ceq 'target-preserved') 'Junction target was changed'
        } finally {
            Check ((Get-FullPath $junction).StartsWith((Get-FullPath $test.Path) + '\', [StringComparison]::Ordinal)) 'Junction removal escaped test root'
            Check (([IO.File]::GetAttributes($junction) -band [IO.FileAttributes]::ReparsePoint) -ne 0) 'Expected test junction is not a reparse point'
            [IO.Directory]::Delete($junction)
            $junction = $null
        }
    }
    # These are deliberately non-product ZIP fixtures. No formal .26 release is
    # needed to test input refusals, and no successful installation is attempted.
    $fixturePairRoot = Join-Path $test.Path 'synthetic-pair-25-26'
    [void][IO.Directory]::CreateDirectory($fixturePairRoot)
    $fixtureFirst = Join-Path $fixturePairRoot 'HarborDock-0.6.0-preview.25-windows-x64-candidate.zip'
    $fixtureSecond = Join-Path $fixturePairRoot 'HarborDock-0.6.0-preview.26-windows-x64-candidate.zip'
    $fixtureArchive = FixtureZip @('preflight-fixture.txt')
    Copy-VerifiedArtifact $fixtureArchive $fixtureFirst (Get-Sha256 $fixtureArchive)
    Copy-VerifiedArtifact $fixtureArchive $fixtureSecond (Get-Sha256 $fixtureArchive)
    $fixtureInputs = [ordered]@{
        FirstZip=$fixtureFirst;FirstZipSHA256=(Get-Sha256 $fixtureFirst);FirstVersion='0.6.0-preview.25'
        SecondZip=$fixtureSecond;SecondZipSHA256=(Get-Sha256 $fixtureSecond);SecondVersion='0.6.0-preview.26'
    }
    $fixtureFingerprints = @((Get-LocalFingerprint $fixtureFirst), (Get-LocalFingerprint $fixtureSecond))
    $fixtureEnvironment = @{
        LOCALAPPDATA=(Join-Path $fixturePairRoot 'Local');APPDATA=(Join-Path $fixturePairRoot 'Roaming')
        TEMP=(Join-Path $fixturePairRoot 'Temp');TMP=(Join-Path $fixturePairRoot 'Temp')
        PSModulePath=(Join-Path $PSHOME 'Modules')
    }
    foreach ($directory in @($fixtureEnvironment.LOCALAPPDATA,$fixtureEnvironment.APPDATA,$fixtureEnvironment.TEMP)) {
        [void][IO.Directory]::CreateDirectory($directory)
    }
    foreach ($directory in @($fixtureEnvironment.LOCALAPPDATA,$fixtureEnvironment.APPDATA)) {
        $profile = Join-Path $directory 'HarborDesk'
        [void][IO.Directory]::CreateDirectory($profile)
        $sentinel = Join-Path $profile 'guard-sentinel.json'
        [IO.File]::WriteAllText($sentinel, '{"fixture":"guard-preserve-v1"}', [Text.UTF8Encoding]::new($false))
        $fixtureFingerprints += Get-LocalFingerprint $sentinel
    }
    Case 'synthetic-25-26-explicit-adjacent-contract-is-supported' {
        Check ((Resolve-InputMode $fixtureInputs) -ceq 'local-verified-packages') 'Explicit .25/.26 inputs did not select local mode'
        foreach ($role in @('First','Second')) {
            $descriptor = Read-LocalPortableInput $fixtureInputs[($role + 'Zip')] $fixtureInputs[($role + 'ZipSHA256')] $fixtureInputs[($role + 'Version')]
            Check ($descriptor.Version -ceq $fixtureInputs[($role + 'Version')] -and
                $descriptor.ZipSHA256 -ceq $fixtureInputs[($role + 'ZipSHA256')]) 'Preflight changed the expected .25/.26 version or digest'
        }
    }
    foreach ($badVersion in @('0.6.0-preview.026','0.6.0-preview.26-dev','0.6.0-preview.26+repacked')) {
        $alias = $badVersion
        Case ('synthetic-25-26-refuses-version-alias-' + $alias) {
            Rejects { Compare-ReleaseVersions '0.6.0-preview.25' $alias } 'outside the supported'
        }
    }
    Case 'synthetic-25-26-reversed-order-is-rejected' {
        Rejects { Compare-ReleaseVersions '0.6.0-preview.26' '0.6.0-preview.25' } 'must be newer'
    }
    Case 'synthetic-25-26-trusted-copy-does-not-recompute-wrong-digest' {
        $destination = Join-Path $fixturePairRoot 'refused.zip'
        Rejects { Copy-VerifiedArtifact $fixtureSecond $destination ('0' * 64) } 'trusted digest before copying'
        Check (-not (Test-Path -LiteralPath $destination)) 'A refused package created an output copy'
    }
    $fixtureEntry = Join-Path $PSScriptRoot 'Invoke-UserInstallPairQa.ps1'
    $fixtureHost = Join-Path $PSHOME $(if ($PSVersionTable.PSEdition -eq 'Core') {'pwsh.exe'} else {'powershell.exe'})
    $fixtureReport = Join-Path $realQaRoot ('QA\refused-synthetic-25-26-' + [guid]::NewGuid().ToString('N') + '.json')
    $history24 = Join-Path $realQaRoot 'QA\user-install-pair-24-25-local-20261212.json'
    $history24Fingerprint = Get-LocalFingerprint $history24
    $fixtureCliCases = @(
        @{Name='missing-first-trusted-hash';Omit='FirstZipSHA256';Change=@{};Reason='missing FirstZipSHA256'},
        @{Name='missing-second-trusted-hash';Omit='SecondZipSHA256';Change=@{};Reason='missing SecondZipSHA256'},
        @{Name='wrong-first-trusted-hash';Omit='';Change=@{FirstZipSHA256=('0' * 64)};Reason='explicit trusted SHA256'},
        @{Name='wrong-second-trusted-hash';Omit='';Change=@{SecondZipSHA256=('0' * 64)};Reason='explicit trusted SHA256'},
        @{Name='old-package-as-new';Omit='';Change=@{SecondZip=$fixtureFirst};Reason='filename does not match'},
        @{Name='new-package-as-old';Omit='';Change=@{FirstZip=$fixtureSecond};Reason='filename does not match'},
        @{Name='skip-26';Omit='';Change=@{SecondVersion='0.6.0-preview.27'};Reason='adjacent previews of the same core'},
        @{Name='same-version';Omit='';Change=@{SecondVersion='0.6.0-preview.25'};Reason='must be newer'},
        @{Name='different-core';Omit='';Change=@{SecondVersion='0.7.0-preview.26'};Reason='adjacent previews of the same core'},
        @{Name='development-version';Omit='';Change=@{SecondVersion='0.6.0-preview.26-dev'};Reason='outside the supported'},
        @{Name='directory-instead-of-archive';Omit='';Change=@{SecondZip=$fixturePairRoot};Reason='does not exist'},
        @{Name='historical-24-25-receipt-overwrite';Omit='';Change=@{ReportPath=$history24};Reason='overwrite an existing independent QA report'},
        @{Name='report-outside-qa';Omit='';Change=@{ReportPath=(Join-Path $test.Path 'outside-report.json')};Reason='inside tools/user-install-qa'}
    )
    foreach ($cliCase in $fixtureCliCases) {
        Case ('synthetic-25-26-cli-' + $cliCase.Name) {
            $inputs = [ordered]@{}
            foreach ($key in $fixtureInputs.Keys) { if ($key -cne $cliCase.Omit) { $inputs[$key] = $fixtureInputs[$key] } }
            $inputs['ReportPath'] = $fixtureReport
            # Should an earlier guard regress, this invalid commit stops before
            # any download. It cannot turn a synthetic fixture into real QA.
            $inputs['InstallerCommit'] = 'synthetic-no-network'
            foreach ($key in $cliCase.Change.Keys) { $inputs[$key] = $cliCase.Change[$key] }
            $childArgs = @('-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass','-File',$fixtureEntry)
            foreach ($key in $inputs.Keys) { $childArgs += @([string]('-' + $key),[string]$inputs[$key]) }
            $response = Invoke-Process $fixtureHost $childArgs $test.Path $fixtureEnvironment 30000
            Check ($response.ExitCode -ne 0 -and $response.Stderr -like ('*' + $cliCase.Reason + '*')) ('Synthetic CLI refused for the wrong reason: ' + (Redact-LocalPaths $response.Stderr))
            Check ([string]::IsNullOrWhiteSpace($response.Stdout)) 'Rejected synthetic input wrote a success response'
            Check (-not (Test-Path -LiteralPath $fixtureReport)) 'Rejected synthetic input created a success receipt'
            Assert-LocalFingerprint $history24Fingerprint
            foreach ($fingerprint in $fixtureFingerprints) { Assert-LocalFingerprint $fingerprint }
            Check (-not (Test-Path -LiteralPath (Join-Path $fixtureEnvironment.LOCALAPPDATA 'Programs'))) 'Rejected synthetic input created an installation tree'
            foreach ($directory in @($fixtureEnvironment.LOCALAPPDATA,$fixtureEnvironment.APPDATA)) {
                Check (@(Get-PlainFiles $directory).Count -eq 1) 'Rejected synthetic input created extra configuration files'
            }
        }
    }
    Case 'synthetic-25-26-original-fixtures-and-history-remain-unchanged' {
        Assert-LocalFingerprint $history24Fingerprint
        foreach ($fingerprint in $fixtureFingerprints) { Assert-LocalFingerprint $fingerprint }
    }
    if ($guardRealInputs.Count -gt 0) {
        $null = Resolve-InputMode $guardRealInputs
        Check ($guardRealInputs.Contains('InstallerZipPath') -and -not [string]::IsNullOrWhiteSpace($guardRealInputs.InstallerZipPath)) 'Actual CLI refusals require the original local InstallerZipPath for offline execution'
        $null = Read-LocalPortableInput $guardRealInputs.FirstZip $guardRealInputs.FirstZipSHA256 $guardRealInputs.FirstVersion
        $null = Read-LocalPortableInput $guardRealInputs.SecondZip $guardRealInputs.SecondZipSHA256 $guardRealInputs.SecondVersion
        Check ((Get-Sha256 $guardRealInputs.InstallerZipPath) -ceq 'a396795852953c16fef571d905643185fd31c6117f66a6d978c6e07a7a76ae90') 'Actual CLI checks require the pinned original installer archive'
        $originalFingerprints = @()
        foreach ($path in @($guardRealInputs.FirstZip,$guardRealInputs.SecondZip,$guardRealInputs.InstallerZipPath)) { $originalFingerprints += Get-LocalFingerprint $path }
        $actualEntry = Join-Path $PSScriptRoot 'Invoke-UserInstallPairQa.ps1'
        $actualHost = Join-Path $PSHOME $(if ($PSVersionTable.PSEdition -eq 'Core') {'pwsh.exe'} else {'powershell.exe'})
        $refusedReport = Join-Path $realQaRoot ('QA\refused-input-' + [guid]::NewGuid().ToString('N') + '.json')
        $originalHistory = Join-Path $realQaRoot 'QA\user-install-pair-22-23.json'
        Check (Test-Path -LiteralPath $originalHistory -PathType Leaf) 'Actual overwrite refusal needs the preserved historical receipt'
        $historyFingerprint = Get-LocalFingerprint $originalHistory
        $firstPreview = [long]($guardRealInputs.FirstVersion -split '\.')[-1]
        $secondPreview = [long]($guardRealInputs.SecondVersion -split '\.')[-1]
        $versionPrefix = $guardRealInputs.FirstVersion.Substring(0, $guardRealInputs.FirstVersion.LastIndexOf('.') + 1)
        $renamedDirectory = Join-Path $test.Path 'renamed-real-zips'
        [void][IO.Directory]::CreateDirectory($renamedDirectory)
        $renamedFirst = Join-Path $renamedDirectory ('HarborDock-' + $versionPrefix + ($firstPreview + 1) + '-windows-x64-candidate.zip')
        $renamedSecond = Join-Path $renamedDirectory ('HarborDock-' + $versionPrefix + ($secondPreview + 1) + '-windows-x64-candidate.zip')
        Copy-VerifiedArtifact $guardRealInputs.FirstZip $renamedFirst $guardRealInputs.FirstZipSHA256
        Copy-VerifiedArtifact $guardRealInputs.SecondZip $renamedSecond $guardRealInputs.SecondZipSHA256
        $cliCases = @(
            @{Name='missing-first-hash';Omit='FirstZipSHA256';Change=@{};Reason='missing FirstZipSHA256'},
            @{Name='missing-second-hash';Omit='SecondZipSHA256';Change=@{};Reason='missing SecondZipSHA256'},
            @{Name='wrong-first-hash';Omit='';Change=@{FirstZipSHA256=('0' * 64)};Reason='explicit trusted SHA256'},
            @{Name='wrong-second-hash';Omit='';Change=@{SecondZipSHA256=('0' * 64)};Reason='explicit trusted SHA256'},
            @{Name='malformed-hash';Omit='';Change=@{FirstZipSHA256='not-a-sha256'};Reason='full trusted SHA256'},
            @{Name='wrong-explicit-version';Omit='';Change=@{FirstVersion=($versionPrefix + ($firstPreview - 1));SecondVersion=$guardRealInputs.FirstVersion};Reason='filename does not match'},
            @{Name='nonadjacent-pair';Omit='';Change=@{SecondVersion=($versionPrefix + ($secondPreview + 1))};Reason='adjacent previews of the same core'},
            @{Name='same-version';Omit='';Change=@{SecondVersion=$guardRealInputs.FirstVersion};Reason='must be newer'},
            @{Name='cross-core-pair';Omit='';Change=@{SecondVersion=('1.0.0-preview.' + $secondPreview)};Reason='adjacent previews of the same core'},
            @{Name='mixed-download-and-local-trust';Omit='';Change=@{FirstCommit=('0' * 40)};Reason='cannot be mixed'},
            @{Name='historical-receipt-overwrite';Omit='';Change=@{ReportPath=$originalHistory};Reason='overwrite an existing independent QA report'},
            @{Name='renamed-zips-cannot-spoof-internal-version';Omit='';Change=@{FirstZip=$renamedFirst;SecondZip=$renamedSecond;FirstVersion=($versionPrefix + ($firstPreview + 1));SecondVersion=($versionPrefix + ($secondPreview + 1))};Reason='stage=authenticate-both-portable-packages'}
        )
        foreach ($cliCase in $cliCases) {
            Case ('actual-cli-' + $cliCase.Name) {
                $inputs = [ordered]@{}
                foreach ($key in $guardRealInputs.Keys) { if ($key -cne $cliCase.Omit) { $inputs[$key] = $guardRealInputs[$key] } }
                $inputs['ReportPath'] = $refusedReport
                foreach ($key in $cliCase.Change.Keys) { $inputs[$key] = $cliCase.Change[$key] }
                $childArgs = @('-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass','-File',$actualEntry)
                foreach ($key in $inputs.Keys) { $childArgs += @([string]('-' + $key),[string]$inputs[$key]) }
                $response = Invoke-Process $actualHost $childArgs $test.Path @{} 90000
                Check ($response.ExitCode -ne 0 -and $response.Stderr -like ('*' + $cliCase.Reason + '*')) ('Actual CLI refused for the wrong reason: ' + (Redact-LocalPaths $response.Stderr))
                Check ([string]::IsNullOrWhiteSpace($response.Stdout)) 'Rejected CLI input wrote a success response'
                Check (-not (Test-Path -LiteralPath $refusedReport)) 'Rejected CLI input created a success receipt'
                Assert-LocalFingerprint $historyFingerprint
            }
        }
        foreach ($fingerprint in $originalFingerprints) { Assert-LocalFingerprint $fingerprint }
    }
} finally {
    $script:QaRoot = $realQaRoot
    Assert-CleanupTree $test.Path $test.Parent $test.Name
    $cleanupCompleted = $true
}

$failed = @($script:Cases.ToArray() | Where-Object { $_.result -ceq 'failed' })
$receipt = [ordered]@{
    schema_version=1
    result=$(if ($failed.Count) {'failed'} else {'passed'})
    recorded_utc=[DateTime]::UtcNow.ToString('o')
    kind='offline lightweight QA-entry guard regressions'
    qa_tool_sha256=(Get-Sha256 (Join-Path $PSScriptRoot 'Invoke-UserInstallPairQa.ps1'))
    test_tool_sha256=(Get-Sha256 $PSCommandPath)
    edition=$PSVersionTable.PSEdition
    powershell_version=$PSVersionTable.PSVersion.ToString()
    cases=@($script:Cases.ToArray())
    completed=$script:Cases.Count - $failed.Count
    failed=$failed.Count
    actual_original_zip_cli_refusals=@($script:Cases.ToArray() | Where-Object { $_.name.StartsWith('actual-cli-') -and $_.result -ceq 'passed' }).Count
    synthetic_25_26_cli_refusals=@($script:Cases.ToArray() | Where-Object { $_.name.StartsWith('synthetic-25-26-cli-') -and $_.result -ceq 'passed' }).Count
    original_pair=$(if ($guardRealInputs.Count -gt 0) { @(
        [ordered]@{version=$guardRealInputs.FirstVersion;zip_sha256=$guardRealInputs.FirstZipSHA256.ToLowerInvariant()},
        [ordered]@{version=$guardRealInputs.SecondVersion;zip_sha256=$guardRealInputs.SecondZipSHA256.ToLowerInvariant()}
    ) } else { @() })
    temporary_tree_removed=$cleanupCompleted
    product_ui_launched=$false
    product_executable_launched=$false
    formal_installation_acceptance_executed=$false
}
if ($guardReport) { $json = Write-QaReport $guardReport $receipt }
else { $json = $receipt | ConvertTo-Json -Depth 12 }
[Console]::Out.WriteLine($json)
if ($failed.Count) { exit 1 }
