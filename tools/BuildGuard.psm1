$script:HarborReserveC = [int64](60 * 1GB)
$script:HarborReserveF = [int64](150 * 1GB)
$script:HarborDefaultPeakGiB = [decimal]1
$script:HarborMetadataReserveBytes = [int64](4MB)
$script:HarborRunIdPattern = '^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$'

function Resolve-HarborGuardPath {
    param([Parameter(Mandatory)][string]$Path)

    $resolved = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Path)
    $full = [IO.Path]::GetFullPath($resolved)
    $root = [IO.Path]::GetPathRoot($full)
    if ($full.Length -gt $root.Length) {
        $full = $full.TrimEnd([char[]]@('\', '/'))
    }
    return $full
}

function Assert-HarborGateDrive {
    param([Parameter(Mandatory)][string]$Path)

    $root = [IO.Path]::GetPathRoot($Path)
    if ($root -notmatch '^[A-Za-z]:\\$') {
        throw "Unsupported path volume (expected a local C or F drive): $Path"
    }
    $letter = $root.Substring(0, 1).ToUpperInvariant()
    if ($letter -ne 'C' -and $letter -ne 'F') {
        throw "Unsupported path volume '$letter' (only C and F have fixed disk reserves): $Path"
    }
    return $letter
}

function Assert-HarborNoReparseInPath {
    param([Parameter(Mandatory)][string]$Path)

    $full = [IO.Path]::GetFullPath($Path)
    $root = [IO.Path]::GetPathRoot($full)
    $relative = $full.Substring($root.Length).TrimStart([char[]]@('\', '/'))
    if (!$relative) { return }
    $cursor = $root.TrimEnd('\') + '\'
    foreach ($part in $relative.Split([char[]]@('\', '/'), [StringSplitOptions]::RemoveEmptyEntries)) {
        $cursor = Join-Path -Path $cursor -ChildPath $part
        if ([IO.File]::Exists($cursor) -or [IO.Directory]::Exists($cursor)) {
            $attributes = [IO.File]::GetAttributes($cursor)
            if (($attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
                throw "Refusing a reparse point in guarded path: $cursor"
            }
        } else {
            break
        }
    }
}

function Test-HarborPathWithin {
    param(
        [Parameter(Mandatory)][string]$Path,
        [Parameter(Mandatory)][string]$Parent
    )

    $childText = ([IO.Path]::GetFullPath($Path)).TrimEnd('\').ToLowerInvariant()
    $parentText = ([IO.Path]::GetFullPath($Parent)).TrimEnd('\').ToLowerInvariant()
    return ($childText -eq $parentText -or $childText.StartsWith($parentText + '\'))
}

function Assert-HarborGuardLayout {
    param(
        [Parameter(Mandatory)][string]$SourceRoot,
        [Parameter(Mandatory)][string]$TargetDir,
        [Parameter(Mandatory)][string]$EvidenceRoot,
        [Parameter(Mandatory)][string]$LedgerRoot
    )

    $source = Resolve-HarborGuardPath $SourceRoot
    $target = Resolve-HarborGuardPath $TargetDir
    $evidence = Resolve-HarborGuardPath $EvidenceRoot
    $ledger = Resolve-HarborGuardPath $LedgerRoot

    if (![IO.Directory]::Exists($source)) {
        throw "Source root does not exist: $source"
    }
    if ($target -eq $source -or (Test-HarborPathWithin -Path $source -Parent $target)) {
        throw "Target directory must not equal or contain the source root: $target"
    }
    $evidenceOverlapsSource = (Test-HarborPathWithin -Path $evidence -Parent $source) -or (Test-HarborPathWithin -Path $source -Parent $evidence)
    $evidenceOverlapsTarget = (Test-HarborPathWithin -Path $evidence -Parent $target) -or (Test-HarborPathWithin -Path $target -Parent $evidence)
    if ($evidenceOverlapsSource -or $evidenceOverlapsTarget) {
        throw "Evidence root must be separate from source and target directories: $evidence"
    }
    $ledgerOverlapsSource = (Test-HarborPathWithin -Path $ledger -Parent $source) -or (Test-HarborPathWithin -Path $source -Parent $ledger)
    $ledgerOverlapsTarget = (Test-HarborPathWithin -Path $ledger -Parent $target) -or (Test-HarborPathWithin -Path $target -Parent $ledger)
    $ledgerOverlapsEvidence = (Test-HarborPathWithin -Path $ledger -Parent $evidence) -or (Test-HarborPathWithin -Path $evidence -Parent $ledger)
    if ($ledgerOverlapsSource -or $ledgerOverlapsTarget -or $ledgerOverlapsEvidence) {
        throw "Cache ledger root must be separate from source, target, and evidence directories: $ledger"
    }

    $targetDrive = Assert-HarborGateDrive $target
    $evidenceDrive = Assert-HarborGateDrive $evidence
    $ledgerDrive = Assert-HarborGateDrive $ledger
    Assert-HarborNoReparseInPath $target
    Assert-HarborNoReparseInPath $evidence
    Assert-HarborNoReparseInPath $ledger

    return [pscustomobject]@{
        SourceRoot = $source
        TargetDir = $target
        EvidenceRoot = $evidence
        LedgerRoot = $ledger
        TargetDrive = $targetDrive
        EvidenceDrive = $evidenceDrive
        LedgerDrive = $ledgerDrive
    }
}

function Get-HarborDefaultRoots {
    param(
        [string]$EvidenceRoot,
        [string]$CacheLedgerRoot
    )

    $localAppData = $env:LOCALAPPDATA
    if ([string]::IsNullOrWhiteSpace($localAppData)) {
        $localAppData = Join-Path $env:USERPROFILE 'AppData\Local'
    }
    if ([string]::IsNullOrWhiteSpace($EvidenceRoot)) {
        $EvidenceRoot = $env:HARBORDOCK_EVIDENCE_ROOT
    }
    if ([string]::IsNullOrWhiteSpace($EvidenceRoot)) {
        $EvidenceRoot = Join-Path $localAppData 'HarborDock\evidence'
    }
    if ([string]::IsNullOrWhiteSpace($CacheLedgerRoot)) {
        $CacheLedgerRoot = $env:HARBORDOCK_CACHE_LEDGER_ROOT
    }
    if ([string]::IsNullOrWhiteSpace($CacheLedgerRoot)) {
        $CacheLedgerRoot = Join-Path $localAppData 'HarborDock\cache-ledger'
    }
    return [pscustomobject]@{
        EvidenceRoot = Resolve-HarborGuardPath $EvidenceRoot
        LedgerRoot = Resolve-HarborGuardPath $CacheLedgerRoot
    }
}

function Get-HarborSha256Text {
    param([Parameter(Mandatory)][string]$Text)

    $sha = [Security.Cryptography.SHA256]::Create()
    try {
        $bytes = [Text.Encoding]::UTF8.GetBytes($Text.ToLowerInvariant())
        return ([BitConverter]::ToString($sha.ComputeHash($bytes))).Replace('-', '').ToLowerInvariant()
    } finally {
        $sha.Dispose()
    }
}

function Get-HarborFileSha256 {
    param([Parameter(Mandatory)][string]$Path)

    $sha = [Security.Cryptography.SHA256]::Create()
    $stream = [IO.File]::Open($Path, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
    try {
        return ([BitConverter]::ToString($sha.ComputeHash($stream))).Replace('-', '').ToLowerInvariant()
    } finally {
        $stream.Dispose()
        $sha.Dispose()
    }
}

function Get-HarborCacheId {
    param([Parameter(Mandatory)][string]$TargetDir)

    $normalized = (Resolve-HarborGuardPath $TargetDir).ToLowerInvariant()
    return 'cache-' + (Get-HarborSha256Text $normalized).Substring(0, 16)
}

function Resolve-HarborPeakBytes {
    param(
        [object]$ExplicitGiB,
        [Parameter(Mandatory)][string]$EnvironmentVariable,
        [Parameter(Mandatory)][decimal]$DefaultGiB
    )

    $value = $null
    $source = 'explicit'
    if ($null -ne $ExplicitGiB) {
        try {
            $value = [decimal]$ExplicitGiB
        } catch {
            throw "Peak value for $EnvironmentVariable is not a decimal number."
        }
    } else {
        $text = [Environment]::GetEnvironmentVariable($EnvironmentVariable)
        if (![string]::IsNullOrWhiteSpace($text)) {
            [decimal]$parsed = 0
            if (![decimal]::TryParse($text, [Globalization.NumberStyles]::Number,
                    [Globalization.CultureInfo]::InvariantCulture, [ref]$parsed)) {
                throw "$EnvironmentVariable must be a decimal GiB value."
            }
            $value = $parsed
            $source = 'environment'
        } else {
            $value = $DefaultGiB
            $source = 'default'
        }
    }
    if ($value -lt 0 -or $value -gt 1048576) {
        throw "Peak GiB must be between 0 and 1048576."
    }
    $bytes = [int64][decimal]::Ceiling([decimal]$value * [decimal]1073741824)
    return [pscustomobject]@{
        Gib = [decimal]$value
        Bytes = $bytes
        Source = $source
    }
}

function Get-HarborDiskFreeBytes {
    param([scriptblock]$AvailableBytesProvider)

    if ($null -ne $AvailableBytesProvider) {
        $value = & $AvailableBytesProvider
        if ($null -eq $value) { throw 'Available bytes provider returned no data.' }
        $c = [int64]$value.C
        $f = [int64]$value.F
    } else {
        $cDrive = [IO.DriveInfo]::new('C:\')
        $fDrive = [IO.DriveInfo]::new('F:\')
        if (!$cDrive.IsReady -or !$fDrive.IsReady) { throw 'A guarded drive (C or F) is unavailable.' }
        $c = [int64]$cDrive.AvailableFreeSpace
        $f = [int64]$fDrive.AvailableFreeSpace
    }
    if ($c -lt 0 -or $f -lt 0) { throw 'Available disk bytes cannot be negative.' }
    return @{ C = $c; F = $f }
}

function Get-HarborCurrentProcessIdentity {
    $process = [Diagnostics.Process]::GetCurrentProcess()
    return [pscustomobject]@{
        Pid = $process.Id
        ProcessStartUtc = $process.StartTime.ToUniversalTime().ToString('o')
    }
}

function Test-HarborReservationOwner {
    param(
        [Parameter(Mandatory)]$Reservation,
        [scriptblock]$ProcessProbe
    )

    if ($null -ne $ProcessProbe) {
        return [bool](& $ProcessProbe ([int]$Reservation.pid) ([string]$Reservation.process_start_utc))
    }
    try {
        $process = [Diagnostics.Process]::GetProcessById([int]$Reservation.pid)
    } catch {
        return $false
    }
    try {
        if ($process.HasExited) { return $false }
        $actual = $process.StartTime.ToUniversalTime()
        $stored = [datetime]::Parse([string]$Reservation.process_start_utc,
            [Globalization.CultureInfo]::InvariantCulture,
            [Globalization.DateTimeStyles]::RoundtripKind).ToUniversalTime()
        return ([math]::Abs(($actual - $stored).TotalSeconds) -lt 2)
    } catch [System.ComponentModel.Win32Exception] {
        return $true
    } catch {
        return $false
    } finally {
        $process.Dispose()
    }
}

function Get-HarborActiveReservations {
    param(
        [Parameter(Mandatory)][string]$LedgerRoot,
        [scriptblock]$ProcessProbe,
        [switch]$PruneStale
    )

    $directory = Join-Path $LedgerRoot 'reservations'
    if (![IO.Directory]::Exists($directory)) { return @() }
    $active = New-Object System.Collections.ArrayList
    foreach ($file in [IO.Directory]::GetFiles($directory, '*.json')) {
        try {
            $reservation = [IO.File]::ReadAllText($file, [Text.Encoding]::UTF8) | ConvertFrom-Json
        } catch {
            throw "Reservation file is unreadable; refusing to ignore the budget: $file"
        }
        if ($null -eq $reservation -or $null -eq $reservation.pid -or
            $null -eq $reservation.process_start_utc -or
            $null -eq $reservation.reserved_c_bytes -or $null -eq $reservation.reserved_f_bytes) {
            throw "Reservation file is incomplete; refusing to ignore the budget: $file"
        }
        if (Test-HarborReservationOwner -Reservation $reservation -ProcessProbe $ProcessProbe) {
            $null = $active.Add($reservation)
        } elseif ($PruneStale) {
            Remove-Item -LiteralPath $file -Force -ErrorAction SilentlyContinue
        }
    }
    return @($active.ToArray())
}

function Enter-HarborExclusiveFileLock {
    param(
        [Parameter(Mandatory)][string]$Path,
        [int]$TimeoutMs = 0
    )

    $parent = [IO.Path]::GetDirectoryName($Path)
    $null = [IO.Directory]::CreateDirectory($parent)
    $watch = [Diagnostics.Stopwatch]::StartNew()
    while ($true) {
        try {
            return [IO.File]::Open($Path, [IO.FileMode]::OpenOrCreate,
                [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
        } catch [IO.IOException] {
            if ($watch.ElapsedMilliseconds -ge $TimeoutMs) {
                throw "Exclusive lock is busy: $Path"
            }
            Start-Sleep -Milliseconds 50
        }
    }
}

function Write-HarborJsonFile {
    param(
        [Parameter(Mandatory)][string]$Path,
        [Parameter(Mandatory)]$Value
    )

    $parent = [IO.Path]::GetDirectoryName($Path)
    $null = [IO.Directory]::CreateDirectory($parent)
    $json = (ConvertTo-Json -InputObject $Value -Depth 12) + "`n"
    $bytes = [Text.Encoding]::UTF8.GetBytes($json)
    $stream = [IO.File]::Open($Path, [IO.FileMode]::CreateNew,
        [IO.FileAccess]::Write, [IO.FileShare]::None)
    try {
        $stream.Write($bytes, 0, $bytes.Length)
        $stream.Flush($true)
    } finally {
        $stream.Dispose()
    }
}

function Read-HarborJsonFile {
    param([Parameter(Mandatory)][string]$Path)
    return ([IO.File]::ReadAllText($Path, [Text.Encoding]::UTF8) | ConvertFrom-Json)
}

function Get-HarborDirectoryStats {
    param([Parameter(Mandatory)][string]$Path)

    $result = [pscustomobject]@{
        Exists = $false
        Bytes = [int64]0
        Files = [int64]0
        Directories = [int64]0
        SkippedReparsePoints = [int64]0
        Errors = [int64]0
    }
    if (![IO.Directory]::Exists($Path)) { return $result }
    $result.Exists = $true
    $stack = New-Object System.Collections.Stack
    $stack.Push($Path)
    while ($stack.Count -gt 0) {
        $directory = [string]$stack.Pop()
        $result.Directories++
        try {
            foreach ($entry in [IO.Directory]::EnumerateFileSystemEntries($directory)) {
                try {
                    $attributes = [IO.File]::GetAttributes($entry)
                    if (($attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
                        $result.SkippedReparsePoints++
                        continue
                    }
                    if (($attributes -band [IO.FileAttributes]::Directory) -ne 0) {
                        $stack.Push($entry)
                    } else {
                        $result.Files++
                        $result.Bytes += [int64]([IO.FileInfo]::new($entry).Length)
                    }
                } catch {
                    $result.Errors++
                }
            }
        } catch {
            $result.Errors++
        }
    }
    return $result
}

function New-HarborDirectoryEmpty {
    param([Parameter(Mandatory)][string]$Path)

    if ([IO.Directory]::Exists($Path) -or [IO.File]::Exists($Path)) {
        throw "New directory already exists: $Path"
    }
    $null = [IO.Directory]::CreateDirectory($Path)
}

function Assert-HarborRunId {
    param([Parameter(Mandatory)][string]$RunId)

    if ($RunId -notmatch $script:HarborRunIdPattern -or
        $RunId -match '[ .]$' -or
        $RunId -match '^(CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])(\..*)?$') {
        throw "Invalid run id: $RunId"
    }
}

function New-HarborReleaseSnapshot {
    param(
        [Parameter(Mandatory)][string]$SourceExe,
        [Parameter(Mandatory)][string]$RunDirectory,
        [Parameter(Mandatory)][string]$RunId,
        [Parameter(Mandatory)][datetime]$NowUtc
    )

    if (![IO.File]::Exists($SourceExe)) { return $null }
    $attributes = [IO.File]::GetAttributes($SourceExe)
    if (($attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
        throw "Refusing to snapshot a reparse-point executable: $SourceExe"
    }
    $snapshotDirectory = Join-Path $RunDirectory 'snapshot'
    $null = [IO.Directory]::CreateDirectory($snapshotDirectory)
    $partial = Join-Path $snapshotDirectory ('.partial-' + [Guid]::NewGuid().ToString('N'))
    $sourceSha = $null
    $snapshotSha = $null
    $sourceStream = $null
    $outputStream = $null
    try {
        $sourceStream = [IO.File]::Open($SourceExe, [IO.FileMode]::Open,
            [IO.FileAccess]::Read, [IO.FileShare]::Read)
        $sha = [Security.Cryptography.SHA256]::Create()
        try {
            $sourceSha = ([BitConverter]::ToString($sha.ComputeHash($sourceStream))).Replace('-', '').ToLowerInvariant()
        } finally {
            $sha.Dispose()
        }
        $null = $sourceStream.Seek(0, [IO.SeekOrigin]::Begin)
        $outputStream = [IO.File]::Open($partial, [IO.FileMode]::CreateNew,
            [IO.FileAccess]::Write, [IO.FileShare]::None)
        $buffer = New-Object byte[] (1MB)
        while (($read = $sourceStream.Read($buffer, 0, $buffer.Length)) -gt 0) {
            $outputStream.Write($buffer, 0, $read)
        }
        $outputStream.Flush($true)
        $outputStream.Dispose()
        $outputStream = $null
        $snapshotSha = Get-HarborFileSha256 $partial
        if ($snapshotSha -ne $sourceSha) {
            throw "Snapshot hash did not match the locked source executable: $SourceExe"
        }
        $null = $sourceStream.Seek(0, [IO.SeekOrigin]::Begin)
        $sha = [Security.Cryptography.SHA256]::Create()
        try {
            $sourceAfter = ([BitConverter]::ToString($sha.ComputeHash($sourceStream))).Replace('-', '').ToLowerInvariant()
        } finally {
            $sha.Dispose()
        }
        if ($sourceAfter -ne $sourceSha) {
            throw "Source executable changed while it was being snapshotted: $SourceExe"
        }
        $sourceStream.Dispose()
        $sourceStream = $null

        $stamp = $NowUtc.ToUniversalTime().ToString('yyyyMMddTHHmmssfffZ')
        $snapshotName = "HarborDock-release-$stamp-$($sourceSha.Substring(0, 12))-$RunId.exe"
        $snapshotPath = Join-Path $snapshotDirectory $snapshotName
        if ([IO.File]::Exists($snapshotPath) -or [IO.Directory]::Exists($snapshotPath)) {
            throw "Snapshot destination already exists: $snapshotPath"
        }
        [IO.File]::Move($partial, $snapshotPath)
        $finalAttributes = [IO.File]::GetAttributes($snapshotPath)
        [IO.File]::SetAttributes($snapshotPath, ($finalAttributes -bor [IO.FileAttributes]::ReadOnly))

        $manifest = [pscustomobject][ordered]@{
            schema = 'harbordock.artifact-snapshot.v1'
            captured_at_utc = $NowUtc.ToUniversalTime().ToString('o')
            purpose = 'Pre-build snapshot before guarded HarborDock release build'
            source_path = $SourceExe
            snapshot_path = $snapshotPath
            size_bytes = [int64]([IO.FileInfo]::new($snapshotPath).Length)
            sha256 = $snapshotSha
            source_sha256 = $sourceSha
            matches_source = $true
            run_id = $RunId
            read_only = $true
        }
        $manifestPath = Join-Path $RunDirectory 'snapshot.manifest.json'
        Write-HarborJsonFile -Path $manifestPath -Value $manifest
        return [pscustomobject]@{
            SourcePath = $SourceExe
            SnapshotPath = $snapshotPath
            ManifestPath = $manifestPath
            ManifestSha256 = Get-HarborFileSha256 $manifestPath
            SizeBytes = [int64]$manifest.size_bytes
            Sha256 = $snapshotSha
            SourceSha256 = $sourceSha
        }
    } catch {
        if ($null -ne $outputStream) { $outputStream.Dispose() }
        if ($null -ne $sourceStream) { $sourceStream.Dispose() }
        if ([IO.File]::Exists($partial)) {
            try { Remove-Item -LiteralPath $partial -Force -ErrorAction SilentlyContinue } catch {}
        }
        throw
    }
}

function Get-HarborBudgetDecision {
    param(
        [Parameter(Mandatory)]$FreeBytes,
        [Parameter(Mandatory)]$PeakCBytes,
        [Parameter(Mandatory)]$PeakFBytes,
        [Parameter(Mandatory)]$ActiveReservations,
        [Parameter(Mandatory)][int64]$SnapshotBytes,
        [Parameter(Mandatory)][string]$EvidenceDrive,
        [Parameter(Mandatory)][string]$LedgerDrive
    )

    [int64]$activeC = 0
    [int64]$activeF = 0
    foreach ($reservation in $ActiveReservations) {
        $activeC += [int64]$reservation.reserved_c_bytes
        $activeF += [int64]$reservation.reserved_f_bytes
    }
    [int64]$evidenceMetadata = $script:HarborMetadataReserveBytes
    [int64]$ledgerMetadata = $script:HarborMetadataReserveBytes
    [int64]$currentExtraC = [int64]$PeakCBytes.Bytes
    [int64]$currentExtraF = [int64]$PeakFBytes.Bytes
    if ($EvidenceDrive -eq 'C') { $currentExtraC += $SnapshotBytes + $evidenceMetadata }
    if ($EvidenceDrive -eq 'F') { $currentExtraF += $SnapshotBytes + $evidenceMetadata }
    if ($LedgerDrive -eq 'C') { $currentExtraC += $ledgerMetadata }
    if ($LedgerDrive -eq 'F') { $currentExtraF += $ledgerMetadata }
    [int64]$requiredC = $script:HarborReserveC + $activeC + $currentExtraC
    [int64]$requiredF = $script:HarborReserveF + $activeF + $currentExtraF
    $pass = ([int64]$FreeBytes.C -ge $requiredC -and [int64]$FreeBytes.F -ge $requiredF)
    return [pscustomobject][ordered]@{
        passed = $pass
        free_c_bytes = [int64]$FreeBytes.C
        free_f_bytes = [int64]$FreeBytes.F
        reserve_c_bytes = $script:HarborReserveC
        reserve_f_bytes = $script:HarborReserveF
        peak_c = [pscustomobject]@{ gib = $PeakCBytes.Gib; bytes = [int64]$PeakCBytes.Bytes; source = $PeakCBytes.Source }
        peak_f = [pscustomobject]@{ gib = $PeakFBytes.Gib; bytes = [int64]$PeakFBytes.Bytes; source = $PeakFBytes.Source }
        active_c_bytes = $activeC
        active_f_bytes = $activeF
        snapshot_bytes = $SnapshotBytes
        evidence_metadata_bytes = $evidenceMetadata
        ledger_metadata_bytes = $ledgerMetadata
        current_extra_c_bytes = $currentExtraC
        current_extra_f_bytes = $currentExtraF
        required_c_bytes = $requiredC
        required_f_bytes = $requiredF
        remaining_c_after_gate_bytes = [int64]$FreeBytes.C - $requiredC
        remaining_f_after_gate_bytes = [int64]$FreeBytes.F - $requiredF
        active_reservations = @($ActiveReservations | ForEach-Object { $_.run_id })
    }
}

function Register-HarborCache {
    param(
        [Parameter(Mandatory)][string]$LedgerRoot,
        [Parameter(Mandatory)][string]$CacheId,
        [Parameter(Mandatory)][string]$TargetDir,
        [Parameter(Mandatory)][string]$SourceRoot,
        [Parameter(Mandatory)][string]$NowUtc
    )

    $path = Join-Path (Join-Path $LedgerRoot 'caches') ($CacheId + '.json')
    if ([IO.File]::Exists($path)) {
        $registration = Read-HarborJsonFile $path
        if ([string]$registration.cache_id -ne $CacheId -or
            ([string]$registration.target_dir).ToLowerInvariant() -ne $TargetDir.ToLowerInvariant() -or
            ([string]$registration.source_root).ToLowerInvariant() -ne $SourceRoot.ToLowerInvariant()) {
            throw "Cache registration collision or path mismatch: $path"
        }
        return $registration
    }
    $registration = [pscustomobject][ordered]@{
        schema = 'harbordock.cache-registration.v1'
        cache_id = $CacheId
        kind = 'cargo-target'
        target_dir = $TargetDir
        source_root = $SourceRoot
        first_registered_utc = $NowUtc
    }
    Write-HarborJsonFile -Path $path -Value $registration
    return $registration
}

function Invoke-HarborGuardedBuild {
    param(
        [Parameter(Mandatory)][string]$SourceRoot,
        [Parameter(Mandatory)][string]$TargetDir,
        [Parameter(Mandatory)][string[]]$CargoArguments,
        [Parameter(Mandatory)][string[]]$RustFlags,
        [string]$RunLabel = 'build-public',
        [string]$RunId,
        [string]$EvidenceRoot,
        [string]$CacheLedgerRoot,
        [object]$PeakCGiB = $null,
        [object]$PeakFGiB = $null,
        [scriptblock]$CargoRunner,
        [scriptblock]$AvailableBytesProvider,
        [scriptblock]$ProcessProbe,
        [scriptblock]$NowProvider,
        [switch]$PassThru
    )

    $source = Resolve-HarborGuardPath $SourceRoot
    $target = Resolve-HarborGuardPath $TargetDir
    $defaults = Get-HarborDefaultRoots -EvidenceRoot $EvidenceRoot -CacheLedgerRoot $CacheLedgerRoot
    $layout = Assert-HarborGuardLayout -SourceRoot $source -TargetDir $target `
        -EvidenceRoot $defaults.EvidenceRoot -LedgerRoot $defaults.LedgerRoot

    if ([string]::IsNullOrWhiteSpace($RunLabel)) { $RunLabel = 'build-public' }
    $now = if ($null -ne $NowProvider) { [datetime](& $NowProvider) } else { [datetime]::UtcNow }
    $now = $now.ToUniversalTime()
    if ([string]::IsNullOrWhiteSpace($RunId)) {
        $RunId = 'run-' + $now.ToString('yyyyMMddTHHmmssfffZ') + '-' +
            [Guid]::NewGuid().ToString('N').Substring(0, 8)
    }
    Assert-HarborRunId $RunId

    $runDirectory = Join-Path (Join-Path $layout.EvidenceRoot 'runs') $RunId
    if ([IO.Directory]::Exists($runDirectory) -or [IO.File]::Exists($runDirectory)) {
        throw "Evidence run already exists for run id '$RunId': $runDirectory"
    }
    $cacheId = Get-HarborCacheId $target
    $exePath = Join-Path $target 'x86_64-pc-windows-msvc\release\HarborDock.exe'
    $peakC = Resolve-HarborPeakBytes -ExplicitGiB $PeakCGiB -EnvironmentVariable 'HARBORDOCK_PEAK_C_GIB' -DefaultGiB $script:HarborDefaultPeakGiB
    $peakF = Resolve-HarborPeakBytes -ExplicitGiB $PeakFGiB -EnvironmentVariable 'HARBORDOCK_PEAK_F_GIB' -DefaultGiB $script:HarborDefaultPeakGiB
    $process = Get-HarborCurrentProcessIdentity

    if ($null -eq $CargoRunner) {
        $CargoRunner = {
            param([string[]]$Arguments, [ref]$ExitCode)
            & cargo @Arguments
            $ExitCode.Value = $LASTEXITCODE
        }
    }

    $lease = $null
    $leasePath = Join-Path (Join-Path $layout.LedgerRoot 'leases') ($cacheId + '.lock')
    $ledgerLockPath = Join-Path $layout.LedgerRoot 'ledger.lock'
    $reservationPath = $null
    $reservationCreated = $false
    $runClaimed = $false
    $budget = $null
    $snapshot = $null
    $startedUtc = $now.ToString('o')
    $completedUtc = $null
    $cargoExit = $null
    $cargoStartedUtc = $null
    $cargoCompletedUtc = $null
    $beforeStats = $null
    $afterStats = $null
    $startedEventWritten = $false
    $receipt = $null
    $failure = $null
    $currentDirectory = (Get-Location).ProviderPath
    $previousFlags = $env:CARGO_ENCODED_RUSTFLAGS

    try {
        $lease = Enter-HarborExclusiveFileLock -Path $leasePath -TimeoutMs 0
        $ledgerLock = Enter-HarborExclusiveFileLock -Path $ledgerLockPath -TimeoutMs 30000
        try {
            $active = @(Get-HarborActiveReservations -LedgerRoot $layout.LedgerRoot -ProcessProbe $ProcessProbe -PruneStale)
            $free = Get-HarborDiskFreeBytes -AvailableBytesProvider $AvailableBytesProvider
            [int64]$estimatedSnapshotBytes = 0
            if ([IO.File]::Exists($exePath)) {
                $exeAttributes = [IO.File]::GetAttributes($exePath)
                if (($exeAttributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
                    throw "Refusing to use a reparse-point release executable: $exePath"
                }
                $estimatedSnapshotBytes = [int64]([IO.FileInfo]::new($exePath).Length)
            }
            $budget = Get-HarborBudgetDecision -FreeBytes $free -PeakCBytes $peakC -PeakFBytes $peakF `
                -ActiveReservations $active -SnapshotBytes $estimatedSnapshotBytes `
                -EvidenceDrive $layout.EvidenceDrive -LedgerDrive $layout.LedgerDrive
            if (!$budget.passed) {
                throw ("Disk budget exceeded: need >= C {0} bytes / F {1} bytes; free C {2} / F {3}; " +
                    "active reservations C {4} / F {5}.") -f $budget.required_c_bytes, $budget.required_f_bytes,
                    $budget.free_c_bytes, $budget.free_f_bytes, $budget.active_c_bytes, $budget.active_f_bytes
            }

            New-HarborDirectoryEmpty -Path $runDirectory
            Write-HarborJsonFile -Path (Join-Path $runDirectory 'run.claim') -Value ([pscustomobject]@{
                schema = 'harbordock.run-claim.v1'
                run_id = $RunId
                claimed_utc = $startedUtc
                pid = $process.Pid
                process_start_utc = $process.ProcessStartUtc
            })
            $runClaimed = $true
            $null = Register-HarborCache -LedgerRoot $layout.LedgerRoot -CacheId $cacheId `
                -TargetDir $target -SourceRoot $source -NowUtc $startedUtc

            $reservation = [pscustomobject][ordered]@{
                schema = 'harbordock.build-reservation.v1'
                run_id = $RunId
                cache_id = $cacheId
                target_dir = $target
                pid = $process.Pid
                process_start_utc = $process.ProcessStartUtc
                created_utc = $startedUtc
                reserved_c_bytes = [int64]$budget.current_extra_c_bytes
                reserved_f_bytes = [int64]$budget.current_extra_f_bytes
            }
            $reservationPath = Join-Path (Join-Path $layout.LedgerRoot 'reservations') ($RunId + '.json')
            Write-HarborJsonFile -Path $reservationPath -Value $reservation
            $reservationCreated = $true
        } finally {
            if ($null -ne $ledgerLock) { $ledgerLock.Dispose() }
        }

        $snapshot = New-HarborReleaseSnapshot -SourceExe $exePath -RunDirectory $runDirectory `
            -RunId $RunId -NowUtc $now
        $beforeStats = Get-HarborDirectoryStats -Path $target
        $startEvent = [pscustomobject][ordered]@{
            schema = 'harbordock.build-started.v1'
            run_id = $RunId
            label = $RunLabel
            cache_id = $cacheId
            target_dir = $target
            source_root = $source
            started_utc = $startedUtc
            pid = $process.Pid
            process_start_utc = $process.ProcessStartUtc
            budget = $budget
            snapshot = if ($null -eq $snapshot) { $null } else {
                [pscustomobject][ordered]@{
                    source_path = $snapshot.SourcePath
                    snapshot_path = $snapshot.SnapshotPath
                    manifest_path = $snapshot.ManifestPath
                    manifest_sha256 = $snapshot.ManifestSha256
                    size_bytes = $snapshot.SizeBytes
                    sha256 = $snapshot.Sha256
                    source_sha256 = $snapshot.SourceSha256
                }
            }
            target_before = $beforeStats
            cargo_arguments = @($CargoArguments)
        }
        $startPath = Join-Path (Join-Path (Join-Path $layout.LedgerRoot 'events') $RunId) 'build.started.json'
        Write-HarborJsonFile -Path $startPath -Value $startEvent
        $startedEventWritten = $true

        $env:CARGO_ENCODED_RUSTFLAGS = $RustFlags -join [char]31
        Set-Location -LiteralPath $source
        $cargoStarted = if ($null -ne $NowProvider) { [datetime](& $NowProvider) } else { [datetime]::UtcNow }
        $cargoStartedUtc = $cargoStarted.ToUniversalTime().ToString('o')
        $exitCodeBox = $null
        & $CargoRunner $CargoArguments ([ref]$exitCodeBox)
        if ($null -eq $exitCodeBox) {
            throw 'Cargo runner did not return an exit code.'
        }
        $cargoExit = [int]$exitCodeBox
        $cargoCompleted = if ($null -ne $NowProvider) { [datetime](& $NowProvider) } else { [datetime]::UtcNow }
        $cargoCompletedUtc = $cargoCompleted.ToUniversalTime().ToString('o')
        if ($cargoExit -ne 0) {
            throw "cargo build exited with $cargoExit"
        }
    } catch {
        $failure = $_
    } finally {
        try {
            Set-Location -LiteralPath $currentDirectory
            $env:CARGO_ENCODED_RUSTFLAGS = $previousFlags
        } catch {
            if ($null -eq $failure) { $failure = $_ }
        }
        if ($runClaimed) {
            try {
                $completed = if ($null -ne $NowProvider) { [datetime](& $NowProvider) } else { [datetime]::UtcNow }
                $completedUtc = $completed.ToUniversalTime().ToString('o')
                $afterStats = Get-HarborDirectoryStats -Path $target
                $postExeExists = [IO.File]::Exists($exePath)
                [int64]$postExeSize = 0
                $postExeSha = $null
                if ($postExeExists) {
                    try {
                        $postExeAttributes = [IO.File]::GetAttributes($exePath)
                        if (($postExeAttributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
                            throw "Release executable is a reparse point: $exePath"
                        }
                        $postExeSize = [int64]([IO.FileInfo]::new($exePath).Length)
                        $postExeSha = Get-HarborFileSha256 $exePath
                    } catch {
                        if ($null -eq $failure) { $failure = $_ }
                    }
                }
                $afterFree = $null
                try {
                    $afterFree = Get-HarborDiskFreeBytes -AvailableBytesProvider $AvailableBytesProvider
                } catch {
                    if ($null -eq $failure) { $failure = $_ }
                }
                $status = if ($null -eq $failure -and $cargoExit -eq 0) { 'passed' } else { 'failed' }
                $errorText = if ($null -eq $failure) { $null } else { [string]$failure.Exception.Message }
                $receipt = [pscustomobject][ordered]@{
                    schema = 'harbordock.build-receipt.v1'
                    run_id = $RunId
                    label = $RunLabel
                    status = $status
                    started_utc = $startedUtc
                    cargo_started_utc = $cargoStartedUtc
                    cargo_completed_utc = $cargoCompletedUtc
                    completed_utc = $completedUtc
                    source_root = $source
                    target_dir = $target
                    cache_id = $cacheId
                    evidence_root = $layout.EvidenceRoot
                    ledger_root = $layout.LedgerRoot
                    pid = $process.Pid
                    process_start_utc = $process.ProcessStartUtc
                    budget = $budget
                    cargo_arguments = @($CargoArguments)
                    cargo_exit_code = $cargoExit
                    snapshot = if ($null -eq $snapshot) { $null } else {
                        [pscustomobject][ordered]@{
                            source_path = $snapshot.SourcePath
                            snapshot_path = $snapshot.SnapshotPath
                            manifest_path = $snapshot.ManifestPath
                            manifest_sha256 = $snapshot.ManifestSha256
                            size_bytes = $snapshot.SizeBytes
                            sha256 = $snapshot.Sha256
                            source_sha256 = $snapshot.SourceSha256
                        }
                    }
                    target_before = $beforeStats
                    target_after = $afterStats
                    target_bytes_delta = if ($null -ne $beforeStats -and $null -ne $afterStats) {
                        [int64]$afterStats.Bytes - [int64]$beforeStats.Bytes
                    } else { $null }
                    target_files_delta = if ($null -ne $beforeStats -and $null -ne $afterStats) {
                        [int64]$afterStats.Files - [int64]$beforeStats.Files
                    } else { $null }
                    pre_build_exe_existed = ($null -ne $snapshot)
                    post_build_exe_exists = $postExeExists
                    post_build_exe_size_bytes = $postExeSize
                    post_build_exe_sha256 = $postExeSha
                    after_free_c_bytes = if ($null -ne $afterFree) { [int64]$afterFree.C } else { $null }
                    after_free_f_bytes = if ($null -ne $afterFree) { [int64]$afterFree.F } else { $null }
                    error = $errorText
                }
                $receiptPath = Join-Path $runDirectory 'receipt.json'
                Write-HarborJsonFile -Path $receiptPath -Value $receipt
                $completedEvent = [pscustomobject][ordered]@{
                    schema = 'harbordock.build-completed.v1'
                    run_id = $RunId
                    status = $status
                    completed_utc = $completedUtc
                    cargo_exit_code = $cargoExit
                    receipt_path = $receiptPath
                    receipt_sha256 = Get-HarborFileSha256 $receiptPath
                    snapshot = $receipt.snapshot
                    target_after = $afterStats
                    error = $errorText
                }
                $completedPath = Join-Path (Join-Path (Join-Path $layout.LedgerRoot 'events') $RunId) 'build.completed.json'
                Write-HarborJsonFile -Path $completedPath -Value $completedEvent
            } catch {
                if ($null -eq $failure) { $failure = $_ }
            }
            try {
                $releaseLock = Enter-HarborExclusiveFileLock -Path $ledgerLockPath -TimeoutMs 30000
                try {
                    if ($reservationCreated -and $null -ne $reservationPath -and [IO.File]::Exists($reservationPath)) {
                        Remove-Item -LiteralPath $reservationPath -Force
                    }
                } finally {
                    $releaseLock.Dispose()
                }
            } catch {
                if ($null -eq $failure) { $failure = $_ }
            }
        }
        if ($null -ne $lease) { $lease.Dispose() }
    }

    if ($null -ne $failure) {
        throw $failure
    }
    if ($PassThru) { return $receipt }
}

function Get-HarborRegisteredCaches {
    param(
        [Parameter(Mandatory)][string]$LedgerRoot,
        [switch]$IncludeSize
    )

    $directory = Join-Path $LedgerRoot 'caches'
    if (![IO.Directory]::Exists($directory)) { return @() }
    $rows = New-Object System.Collections.ArrayList
    foreach ($file in [IO.Directory]::GetFiles($directory, '*.json')) {
        $registration = Read-HarborJsonFile $file
        $target = [string]$registration.target_dir
        $exists = [IO.Directory]::Exists($target)
        $bytes = $null
        $files = $null
        if ($IncludeSize -and $exists) {
            $stats = Get-HarborDirectoryStats -Path $target
            $bytes = $stats.Bytes
            $files = $stats.Files
        }
        $active = $false
        $leasePath = Join-Path (Join-Path $LedgerRoot 'leases') ([string]$registration.cache_id + '.lock')
        if ([IO.File]::Exists($leasePath)) {
            try {
                $probe = [IO.File]::Open($leasePath, [IO.FileMode]::Open,
                    [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
                $probe.Dispose()
            } catch [IO.IOException] {
                $active = $true
            }
        }
        $null = $rows.Add([pscustomobject][ordered]@{
            cache_id = [string]$registration.cache_id
            target_dir = $target
            source_root = [string]$registration.source_root
            first_registered_utc = [string]$registration.first_registered_utc
            exists = $exists
            active = $active
            bytes = $bytes
            files = $files
        })
    }
    return @($rows.ToArray())
}

function Test-HarborEvidence {
    param(
        [Parameter(Mandatory)][string]$EvidenceRoot,
        [Parameter(Mandatory)][string]$LedgerRoot
    )

    $results = New-Object System.Collections.ArrayList
    $runs = Join-Path $EvidenceRoot 'runs'
    if ([IO.Directory]::Exists($runs)) {
        foreach ($run in [IO.Directory]::GetDirectories($runs)) {
            $errors = New-Object System.Collections.ArrayList
            $runId = Split-Path -Leaf $run
            $manifestPath = Join-Path $run 'snapshot.manifest.json'
            $receiptPath = Join-Path $run 'receipt.json'
            $claimPath = Join-Path $run 'run.claim'
            $manifest = $null
            $receipt = $null
            $claim = $null
            if ([IO.File]::Exists($claimPath)) {
                try {
                    $claim = Read-HarborJsonFile $claimPath
                    if ([string]$claim.run_id -ne $runId) {
                        $null = $errors.Add('run claim id does not match its directory')
                    }
                } catch {
                    $null = $errors.Add('run claim is unreadable: ' + [string]$_.Exception.Message)
                }
            }
            if ([IO.File]::Exists($manifestPath)) {
                try {
                    $manifest = Read-HarborJsonFile $manifestPath
                    if ([string]$manifest.schema -ne 'harbordock.artifact-snapshot.v1') {
                        $null = $errors.Add('unexpected snapshot manifest schema')
                    }
                    if ([string]$manifest.run_id -ne $runId) {
                        $null = $errors.Add('snapshot manifest run id does not match its directory')
                    }
                    $snapshotPath = [string]$manifest.snapshot_path
                    if (![IO.File]::Exists($snapshotPath)) {
                        $null = $errors.Add('snapshot file is missing')
                    } else {
                        $attributes = [IO.File]::GetAttributes($snapshotPath)
                        if (($attributes -band [IO.FileAttributes]::ReadOnly) -eq 0) {
                            $null = $errors.Add('snapshot is not read-only')
                        }
                        if ([int64]([IO.FileInfo]::new($snapshotPath).Length) -ne [int64]$manifest.size_bytes) {
                            $null = $errors.Add('snapshot size mismatch')
                        }
                        $actual = Get-HarborFileSha256 $snapshotPath
                        if ($actual -ne [string]$manifest.sha256 -or $actual -ne [string]$manifest.source_sha256) {
                            $null = $errors.Add('snapshot SHA-256 mismatch')
                        }
                    }
                } catch {
                    $null = $errors.Add([string]$_.Exception.Message)
                }
            }
            if ([IO.File]::Exists($receiptPath)) {
                try {
                    $receipt = Read-HarborJsonFile $receiptPath
                    if ([string]$receipt.schema -ne 'harbordock.build-receipt.v1') {
                        $null = $errors.Add('unexpected build receipt schema')
                    }
                    if ([string]$receipt.run_id -ne $runId) {
                        $null = $errors.Add('build receipt run id does not match its directory')
                    }
                    $status = [string]$receipt.status
                    if ($status -ne 'passed' -and $status -ne 'failed') {
                        $null = $errors.Add('build receipt has an invalid status')
                    }
                    if ($status -eq 'passed' -and [int]$receipt.cargo_exit_code -ne 0) {
                        $null = $errors.Add('passed build receipt has a nonzero cargo exit code')
                    }
                    if ($status -eq 'failed' -and [string]::IsNullOrWhiteSpace([string]$receipt.error)) {
                        $null = $errors.Add('failed build receipt has no error')
                    }
                    if ($null -eq $manifest -and $null -ne $receipt.snapshot) {
                        $null = $errors.Add('receipt references a snapshot but the manifest is missing')
                    }
                    if ($null -ne $manifest -and $null -ne $receipt.snapshot) {
                        if ((Get-HarborFileSha256 $manifestPath) -ne [string]$receipt.snapshot.manifest_sha256) {
                            $null = $errors.Add('snapshot manifest SHA-256 does not match receipt')
                        }
                        foreach ($pair in @(
                            @('snapshot_path', 'snapshot_path'),
                            @('sha256', 'sha256'),
                            @('source_sha256', 'source_sha256')
                        )) {
                            if ([string]$receipt.snapshot.($pair[0]) -ne [string]$manifest.($pair[1])) {
                                $null = $errors.Add('receipt snapshot ' + $pair[0] + ' does not match manifest')
                            }
                        }
                    }
                } catch {
                    $null = $errors.Add('build receipt is unreadable: ' + [string]$_.Exception.Message)
                }
            } else {
                $null = $errors.Add('build receipt is missing')
            }
            $null = $results.Add([pscustomobject][ordered]@{
                kind = 'evidence-run'
                path = $run
                passed = ($errors.Count -eq 0)
                errors = @($errors.ToArray())
            })
        }
    }
    $events = Join-Path $LedgerRoot 'events'
    if ([IO.Directory]::Exists($events)) {
        foreach ($eventFile in [IO.Directory]::GetFiles($events, '*.json', [IO.SearchOption]::AllDirectories)) {
            $errors = New-Object System.Collections.ArrayList
            try {
                $event = Read-HarborJsonFile $eventFile
                if (!$event.schema -or !$event.run_id) {
                    $null = $errors.Add('event is missing schema or run_id')
                } else {
                    $parent = Split-Path -Leaf (Split-Path -Parent $eventFile)
                    if ([string]$event.run_id -ne $parent) {
                        $null = $errors.Add('event run id does not match its directory')
                    }
                    if ([string]$event.schema -eq 'harbordock.build-completed.v1') {
                        $receiptPath = [string]$event.receipt_path
                        if (![IO.File]::Exists($receiptPath)) {
                            $null = $errors.Add('completed event receipt is missing')
                        } else {
                            if ((Get-HarborFileSha256 $receiptPath) -ne [string]$event.receipt_sha256) {
                                $null = $errors.Add('completed event receipt SHA-256 does not match')
                            }
                            $eventReceipt = Read-HarborJsonFile $receiptPath
                            if ([string]$eventReceipt.run_id -ne [string]$event.run_id) {
                                $null = $errors.Add('completed event receipt run id does not match')
                            }
                            if ([string]$eventReceipt.status -ne [string]$event.status) {
                                $null = $errors.Add('completed event status does not match receipt')
                            }
                        }
                    } elseif ([string]$event.schema -eq 'harbordock.build-started.v1') {
                        if ($null -ne $event.snapshot -and
                            (Get-HarborFileSha256 ([string]$event.snapshot.manifest_path)) -ne [string]$event.snapshot.manifest_sha256) {
                            $null = $errors.Add('started event snapshot manifest SHA-256 does not match')
                        }
                    } else {
                        $null = $errors.Add('unexpected build event schema')
                    }
                }
            } catch {
                $null = $errors.Add([string]$_.Exception.Message)
            }
            $null = $results.Add([pscustomobject][ordered]@{
                kind = 'ledger-event'
                path = $eventFile
                passed = ($errors.Count -eq 0)
                errors = @($errors.ToArray())
            })
        }
    }
    return @($results.ToArray())
}

function Remove-HarborRegisteredCache {
    param(
        [Parameter(Mandatory)][string]$CacheId,
        [Parameter(Mandatory)][string]$SourceRoot,
        [Parameter(Mandatory)][string]$EvidenceRoot,
        [Parameter(Mandatory)][string]$LedgerRoot
    )

    if ($CacheId -notmatch '^cache-[0-9a-f]{16}$') { throw "Invalid cache id: $CacheId" }
    $registrationPath = Join-Path (Join-Path $LedgerRoot 'caches') ($CacheId + '.json')
    if (![IO.File]::Exists($registrationPath)) { throw "Unknown registered cache id: $CacheId" }
    $registration = Read-HarborJsonFile $registrationPath
    if ([string]$registration.cache_id -ne $CacheId -or [string]$registration.kind -ne 'cargo-target') {
        throw "Cache registration is invalid: $registrationPath"
    }
    $target = Resolve-HarborGuardPath ([string]$registration.target_dir)
    $registeredSource = Resolve-HarborGuardPath ([string]$registration.source_root)
    $source = Resolve-HarborGuardPath $SourceRoot
    $evidence = Resolve-HarborGuardPath $EvidenceRoot
    $ledger = Resolve-HarborGuardPath $LedgerRoot
    if ($registeredSource.ToLowerInvariant() -ne $source.ToLowerInvariant()) {
        throw "Registered cache belongs to a different source root: $registeredSource"
    }
    if ((Get-HarborCacheId $target) -ne $CacheId) { throw 'Registered cache id does not match its path.' }
    if ($target -eq $source -or (Test-HarborPathWithin -Path $source -Parent $target)) {
        throw "Refusing to clean a cache that contains or equals the source root: $target"
    }
    if ((Test-HarborPathWithin -Path $evidence -Parent $target) -or
        (Test-HarborPathWithin -Path $ledger -Parent $target) -or
        (Test-HarborPathWithin -Path $target -Parent $evidence) -or
        (Test-HarborPathWithin -Path $target -Parent $ledger)) {
        throw "Refusing to clean a cache overlapping evidence or ledger roots: $target"
    }
    $root = [IO.Path]::GetPathRoot($target)
    if ($target.Length -le $root.Length) { throw "Refusing to clean a drive root: $target" }
    if (![IO.Directory]::Exists($target)) { throw "Registered cache directory does not exist: $target" }
    Assert-HarborNoReparseInPath $target
    $drive = Assert-HarborGateDrive $target

    $leasePath = Join-Path (Join-Path $ledger 'leases') ($CacheId + '.lock')
    $lease = Enter-HarborExclusiveFileLock -Path $leasePath -TimeoutMs 0
    $quarantine = $null
    $startedUtc = [datetime]::UtcNow.ToString('o')
    $logicalBytes = [int64]0
    $files = [int64]0
    $freeBefore = [int64]0
    $freeAfter = [int64]0
    $deleted = $false
    $errorText = $null
    try {
        $ledgerLock = Enter-HarborExclusiveFileLock -Path (Join-Path $ledger 'ledger.lock') -TimeoutMs 30000
        try {
            $active = @(Get-HarborActiveReservations -LedgerRoot $ledger -PruneStale)
            $matching = @($active | Where-Object {
                [string]$_.cache_id -eq $CacheId -or
                ([string]$_.target_dir).ToLowerInvariant() -eq $target.ToLowerInvariant()
            })
            if ($matching.Count -gt 0) {
                throw "Cache has an active build reservation: $($matching[0].run_id)"
            }
        } finally {
            $ledgerLock.Dispose()
        }

        $stats = Get-HarborDirectoryStats -Path $target
        if ($stats.SkippedReparsePoints -gt 0) {
            throw "Refusing to clean a cache containing reparse points: $target"
        }
        $logicalBytes = $stats.Bytes
        $files = $stats.Files
        $freeBefore = ([IO.DriveInfo]::new(($drive + ':\'))).AvailableFreeSpace
        $parent = [IO.Path]::GetDirectoryName($target)
        $stamp = [datetime]::UtcNow.ToString('yyyyMMddTHHmmssfffZ')
        $quarantine = Join-Path $parent ('.harbordock-clean-' + $CacheId + '-' + $stamp + '-' +
            [Guid]::NewGuid().ToString('N').Substring(0, 8))
        if (!(Test-HarborPathWithin -Path $quarantine -Parent $parent) -or
            ([IO.Path]::GetDirectoryName($quarantine)).ToLowerInvariant() -ne $parent.ToLowerInvariant()) {
            throw "Quarantine path escaped the cache parent directory: $quarantine"
        }
        [IO.Directory]::Move($target, $quarantine)
        if ([IO.Directory]::Exists($target)) {
            throw "Registered cache path was recreated while isolating it: $target"
        }
        Remove-Item -LiteralPath $quarantine -Recurse -Force
        $deleted = $true
        $freeAfter = ([IO.DriveInfo]::new(($drive + ':\'))).AvailableFreeSpace
    } catch {
        $errorText = [string]$_.Exception.Message
        try { $freeAfter = ([IO.DriveInfo]::new(($drive + ':\'))).AvailableFreeSpace } catch {}
    } finally {
        $lease.Dispose()
    }
    $completedUtc = [datetime]::UtcNow.ToString('o')
    $receipt = [pscustomobject][ordered]@{
        schema = 'harbordock.cache-cleanup-receipt.v1'
        cache_id = $CacheId
        target_dir = $target
        started_utc = $startedUtc
        completed_utc = $completedUtc
        passed = $deleted
        logical_bytes = $logicalBytes
        files = $files
        free_before_bytes = $freeBefore
        free_after_bytes = $freeAfter
        reclaimed_bytes = [int64][math]::Max([int64]0, $freeAfter - $freeBefore)
        quarantine_path = $quarantine
        error = $errorText
    }
    $cleanupDir = Join-Path $EvidenceRoot 'cache-cleanups'
    $receiptName = $CacheId + '-' + [datetime]::UtcNow.ToString('yyyyMMddTHHmmssfffZ') + '-' +
        [Guid]::NewGuid().ToString('N').Substring(0, 8) + '.json'
    Write-HarborJsonFile -Path (Join-Path $cleanupDir $receiptName) -Value $receipt
    if (!$deleted) { throw $errorText }
    return $receipt
}

Export-ModuleMember -Function @(
    'Resolve-HarborGuardPath',
    'Assert-HarborGuardLayout',
    'Get-HarborDefaultRoots',
    'Get-HarborCacheId',
    'Resolve-HarborPeakBytes',
    'Get-HarborDiskFreeBytes',
    'Get-HarborActiveReservations',
    'Get-HarborDirectoryStats',
    'Get-HarborBudgetDecision',
    'Invoke-HarborGuardedBuild',
    'Get-HarborRegisteredCaches',
    'Test-HarborEvidence',
    'Remove-HarborRegisteredCache'
)
