[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$modulePath = Join-Path $PSScriptRoot 'BuildGuard.psm1'
Import-Module $modulePath -Force

$script:Passed = 0
$script:Failed = 0
$script:Failures = New-Object System.Collections.ArrayList
$script:TempRoot = Join-Path ([IO.Path]::GetTempPath()) ('harbordock-builguard-test-' + [Guid]::NewGuid().ToString('N'))

function Assert-True {
    param([bool]$Condition, [string]$Message)
    if ($Condition) {
        $script:Passed++
        return
    }
    $script:Failed++
    $null = $script:Failures.Add($Message)
    Write-Host "FAIL: $Message" -ForegroundColor Red
}

function Assert-Equal {
    param($Actual, $Expected, [string]$Message)
    $actualText = if ($null -eq $Actual) { '<null>' } else { [string]$Actual }
    $expectedText = if ($null -eq $Expected) { '<null>' } else { [string]$Expected }
    Assert-True ($actualText -ceq $expectedText) "$Message (expected '$expectedText', got '$actualText')"
}

function Assert-Throws {
    param([scriptblock]$Action, [string]$Pattern, [string]$Message)
    $caught = $null
    try {
        & $Action
    } catch {
        $caught = $_
    }
    if ($null -eq $caught) {
        Assert-True $false "$Message (no exception was thrown)"
        return
    }
    Assert-True (([string]$caught.Exception.Message) -match $Pattern) "$Message (unexpected error: $($caught.Exception.Message))"
}

function Get-TestSha {
    param([string]$Path)
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function New-TestLayout {
    param([string]$Name)
    $base = Join-Path $script:TempRoot $Name
    $source = Join-Path $base 'source'
    $target = Join-Path $base 'target'
    $evidence = Join-Path $base 'evidence'
    $ledger = Join-Path $base 'ledger'
    foreach ($directory in @($source, $target, $evidence, $ledger)) {
        $null = [IO.Directory]::CreateDirectory($directory)
    }
    $null = [IO.Directory]::CreateDirectory((Join-Path $target 'x86_64-pc-windows-msvc\release'))
    return [pscustomobject]@{
        Base = $base
        Source = $source
        Target = $target
        Evidence = $evidence
        Ledger = $ledger
        Exe = Join-Path $target 'x86_64-pc-windows-msvc\release\HarborDock.exe'
    }
}

function Write-TestFile {
    param([string]$Path, [byte[]]$Bytes)
    $parent = [IO.Path]::GetDirectoryName($Path)
    if ($parent) { $null = [IO.Directory]::CreateDirectory($parent) }
    [IO.File]::WriteAllBytes($Path, $Bytes)
}

function Read-TestJson {
    param([string]$Path)
    return ([IO.File]::ReadAllText($Path, [Text.Encoding]::UTF8) | ConvertFrom-Json)
}

$providerAlwaysLarge = { @{ C = [int64]300GB; F = [int64]500GB } }
$fixedNow = [datetime]::Parse('2026-12-18T01:02:03Z').ToUniversalTime()
$nowProvider = { $fixedNow }.GetNewClosure()
$savedPeak = [Environment]::GetEnvironmentVariable('HARBORDOCK_TEST_PEAK_GIB')
$savedRustFlags = $env:CARGO_ENCODED_RUSTFLAGS
$savedLocation = (Get-Location).ProviderPath

try {
    $null = [IO.Directory]::CreateDirectory($script:TempRoot)

    try {
        [Environment]::SetEnvironmentVariable('HARBORDOCK_TEST_PEAK_GIB', $null)
        $defaultPeak = Resolve-HarborPeakBytes -ExplicitGiB $null -EnvironmentVariable 'HARBORDOCK_TEST_PEAK_GIB' -DefaultGiB 1
        Assert-Equal $defaultPeak.Source 'default' 'default peak source'
        Assert-Equal $defaultPeak.Bytes ([int64]1073741824) 'default peak bytes'
        [Environment]::SetEnvironmentVariable('HARBORDOCK_TEST_PEAK_GIB', '2.5')
        $envPeak = Resolve-HarborPeakBytes -ExplicitGiB $null -EnvironmentVariable 'HARBORDOCK_TEST_PEAK_GIB' -DefaultGiB 1
        Assert-Equal $envPeak.Source 'environment' 'environment peak source'
        Assert-Equal $envPeak.Bytes ([int64]2684354560) 'environment peak bytes'
        $explicitPeak = Resolve-HarborPeakBytes -ExplicitGiB ([decimal]0.25) -EnvironmentVariable 'HARBORDOCK_TEST_PEAK_GIB' -DefaultGiB 1
        Assert-Equal $explicitPeak.Source 'explicit' 'explicit peak source'
        Assert-Equal $explicitPeak.Bytes ([int64]268435456) 'explicit peak bytes'
        [Environment]::SetEnvironmentVariable('HARBORDOCK_TEST_PEAK_GIB', 'bad')
        Assert-Throws { Resolve-HarborPeakBytes -ExplicitGiB $null -EnvironmentVariable 'HARBORDOCK_TEST_PEAK_GIB' -DefaultGiB 1 } 'decimal GiB' 'invalid environment peak is rejected'
        Assert-Throws { Resolve-HarborPeakBytes -ExplicitGiB ([decimal]-1) -EnvironmentVariable 'HARBORDOCK_TEST_PEAK_GIB' -DefaultGiB 1 } 'between 0' 'negative explicit peak is rejected'
    } finally {
        [Environment]::SetEnvironmentVariable('HARBORDOCK_TEST_PEAK_GIB', $savedPeak)
    }

    $peakC = Resolve-HarborPeakBytes -ExplicitGiB ([decimal]1) -EnvironmentVariable 'NO_SUCH_HARBOR_ENV' -DefaultGiB 1
    $peakF = Resolve-HarborPeakBytes -ExplicitGiB ([decimal]2) -EnvironmentVariable 'NO_SUCH_HARBOR_ENV' -DefaultGiB 1
    $reservation = [pscustomobject]@{ run_id = 'other-1'; reserved_c_bytes = [int64]1000; reserved_f_bytes = [int64]2000 }
    $snapshotBytes = [int64]12345
    $metadata = [int64](4MB)
    $reserveC = [int64](60GB)
    $reserveF = [int64](150GB)
    $requiredC = $reserveC + $peakC.Bytes + $snapshotBytes + 2 * $metadata + 1000
    $requiredF = $reserveF + $peakF.Bytes + 2000
    $tight = @{ C = $requiredC - 1; F = $requiredF }
    $denied = Get-HarborBudgetDecision -FreeBytes $tight -PeakCBytes $peakC -PeakFBytes $peakF `
        -ActiveReservations @($reservation) -SnapshotBytes $snapshotBytes -EvidenceDrive 'C' -LedgerDrive 'C'
    Assert-True (-not $denied.passed) 'budget rejects one byte below the combined requirement'
    $exact = @{ C = $requiredC; F = $requiredF }
    $allowed = Get-HarborBudgetDecision -FreeBytes $exact -PeakCBytes $peakC -PeakFBytes $peakF `
        -ActiveReservations @($reservation) -SnapshotBytes $snapshotBytes -EvidenceDrive 'C' -LedgerDrive 'C'
    Assert-True $allowed.passed 'budget passes at the exact requirement'
    Assert-Equal $allowed.active_c_bytes ([int64]1000) 'active C reservation is counted'
    Assert-Equal $allowed.active_f_bytes ([int64]2000) 'active F reservation is counted'
    Assert-Equal $allowed.current_extra_c_bytes ($peakC.Bytes + $snapshotBytes + 2 * $metadata) 'C extra includes snapshot and metadata'
    $onF = Get-HarborBudgetDecision -FreeBytes @{ C = $reserveC + $peakC.Bytes; F = $reserveF + $peakF.Bytes + $snapshotBytes + 2 * $metadata } `
        -PeakCBytes $peakC -PeakFBytes $peakF -ActiveReservations @() -SnapshotBytes $snapshotBytes -EvidenceDrive 'F' -LedgerDrive 'F'
    Assert-True $onF.passed 'F evidence and ledger accounting balances'
    Assert-Equal $onF.current_extra_f_bytes ($peakF.Bytes + $snapshotBytes + 2 * $metadata) 'F extra includes F evidence and ledger'

    $layoutTest = New-TestLayout 'layout'
    $insideTarget = Join-Path $layoutTest.Source 'target'
    $validLayout = Assert-HarborGuardLayout -SourceRoot $layoutTest.Source -TargetDir $insideTarget `
        -EvidenceRoot $layoutTest.Evidence -LedgerRoot $layoutTest.Ledger
    Assert-Equal $validLayout.TargetDrive 'C' 'layout resolves target drive'
    Assert-Throws {
        Assert-HarborGuardLayout -SourceRoot $layoutTest.Source -TargetDir $insideTarget `
            -EvidenceRoot (Join-Path $layoutTest.Source 'evidence') -LedgerRoot $layoutTest.Ledger
    } 'Evidence root' 'evidence inside source is rejected'
    Assert-Throws {
        Assert-HarborGuardLayout -SourceRoot $layoutTest.Source -TargetDir $insideTarget `
            -EvidenceRoot $layoutTest.Evidence -LedgerRoot (Join-Path $insideTarget 'ledger')
    } 'Cache ledger root' 'ledger inside target is rejected'
    Assert-Throws {
        Assert-HarborGuardLayout -SourceRoot $layoutTest.Source -TargetDir $layoutTest.Base `
            -EvidenceRoot (Join-Path $layoutTest.Base 'evidence2') -LedgerRoot (Join-Path $layoutTest.Base 'ledger2')
    } 'contain the source root' 'target containing source is rejected'

    $junctionBase = Join-Path $script:TempRoot 'junction'
    $junctionReal = Join-Path $junctionBase 'real'
    $junctionPath = Join-Path $junctionBase 'link'
    $junctionSource = Join-Path $junctionBase 'source'
    $junctionTarget = Join-Path $junctionBase 'target'
    $junctionLedger = Join-Path $junctionBase 'ledger'
    foreach ($directory in @($junctionReal, $junctionSource, $junctionTarget, $junctionLedger)) {
        $null = [IO.Directory]::CreateDirectory($directory)
    }
    $null = New-Item -ItemType Junction -Path $junctionPath -Target $junctionReal
    try {
        Assert-Throws {
            Assert-HarborGuardLayout -SourceRoot $junctionSource -TargetDir $junctionTarget `
                -EvidenceRoot (Join-Path $junctionPath 'evidence') -LedgerRoot $junctionLedger
        } 'reparse point' 'reparse point in evidence path is rejected'
    } finally {
        if ([IO.Directory]::Exists($junctionPath)) { [IO.Directory]::Delete($junctionPath) }
    }

    $success = New-TestLayout 'success'
    $oldExeBytes = [Text.Encoding]::UTF8.GetBytes('old-release-exe-bytes')
    $newExeBytes = [Text.Encoding]::UTF8.GetBytes('new-release-exe-bytes-produced-by-fake-cargo')
    Write-TestFile -Path $success.Exe -Bytes $oldExeBytes
    $oldExeSha = Get-TestSha $success.Exe
    $state = @{
        Calls = 0
        Arguments = $null
        Flags = $null
        WorkingDirectory = $null
        Target = $success.Target
        Exe = $success.Exe
        NewBytes = $newExeBytes
    }
    $successRunner = {
        param([string[]]$Arguments, [ref]$ExitCode)
        $state.Calls++
        $state.Arguments = @($Arguments)
        $state.Flags = $env:CARGO_ENCODED_RUSTFLAGS
        $state.WorkingDirectory = (Get-Location).ProviderPath
        $extra = Join-Path $state.Target 'build-artifacts\extra.bin'
        $null = [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($extra))
        [IO.File]::WriteAllBytes($extra, (New-Object byte[] 8192))
        [IO.File]::WriteAllBytes($state.Exe, $state.NewBytes)
        $ExitCode.Value = 0
    }.GetNewClosure()
    $env:CARGO_ENCODED_RUSTFLAGS = 'preexisting-flags'
    $beforeLocation = (Get-Location).ProviderPath
    $receipt = Invoke-HarborGuardedBuild -SourceRoot $success.Source -TargetDir $success.Target `
        -CargoArguments @('build', '--release', '--offline') -RustFlags @('-Cfoo', '-Cbar') `
        -RunLabel 'test-success' -RunId 'success-1' -EvidenceRoot $success.Evidence `
        -CacheLedgerRoot $success.Ledger -PeakCGiB ([decimal]0.1) -PeakFGiB ([decimal]0.2) `
        -CargoRunner $successRunner -AvailableBytesProvider $providerAlwaysLarge `
        -ProcessProbe { $true } -NowProvider $nowProvider -PassThru
    $envAfter = $env:CARGO_ENCODED_RUSTFLAGS
    $afterLocation = (Get-Location).ProviderPath
    $env:CARGO_ENCODED_RUSTFLAGS = $savedRustFlags
    Assert-Equal $receipt.status 'passed' 'successful guarded build receipt status'
    Assert-Equal $receipt.run_id 'success-1' 'successful guarded build run id'
    Assert-Equal $receipt.cargo_exit_code 0 'successful guarded build cargo exit code'
    Assert-Equal $state.Calls 1 'fake cargo called once'
    Assert-Equal ($state.Arguments -join '|') 'build|--release|--offline' 'cargo arguments are passed unchanged'
    Assert-Equal $state.Flags (@('-Cfoo', '-Cbar') -join [char]31) 'encoded rustflags are visible to cargo'
    Assert-Equal ([IO.Path]::GetFullPath($state.WorkingDirectory).TrimEnd('\').ToLowerInvariant()) ([IO.Path]::GetFullPath($success.Source).TrimEnd('\').ToLowerInvariant()) 'cargo runs from source root'
    Assert-Equal $envAfter 'preexisting-flags' 'previous CARGO_ENCODED_RUSTFLAGS restored'
    Assert-Equal $afterLocation $beforeLocation 'original working directory restored'
    Assert-Equal $receipt.snapshot.sha256 $oldExeSha 'receipt snapshot records old executable hash'
    Assert-True ([IO.File]::Exists($receipt.snapshot.snapshot_path)) 'snapshot executable exists'
    $snapshotAttributes = [IO.File]::GetAttributes($receipt.snapshot.snapshot_path)
    Assert-True (($snapshotAttributes -band [IO.FileAttributes]::ReadOnly) -ne 0) 'snapshot executable is read-only'
    Assert-Equal (Get-TestSha $receipt.snapshot.snapshot_path) $oldExeSha 'snapshot executable bytes preserved'
    $manifest = Read-TestJson $receipt.snapshot.manifest_path
    Assert-Equal $manifest.run_id 'success-1' 'snapshot manifest run id'
    Assert-Equal $manifest.sha256 $oldExeSha 'snapshot manifest hash'
    Assert-True ([bool]$manifest.matches_source) 'snapshot manifest marks source match'
    Assert-Equal (Get-TestSha $receipt.snapshot.manifest_path) $receipt.snapshot.manifest_sha256 'snapshot manifest hash matches receipt'
    $newExeSha = Get-TestSha $success.Exe
    Assert-True ($newExeSha -ne $oldExeSha) 'fake cargo replaced the executable'
    Assert-Equal $receipt.post_build_exe_sha256 $newExeSha 'receipt records new executable hash'
    Assert-True ([int64]$receipt.target_bytes_delta -gt 0) 'receipt records positive target delta'
    Assert-True (-not [IO.File]::Exists((Join-Path $success.Ledger 'reservations\success-1.json'))) 'reservation removed after success'
    $startedPath = Join-Path $success.Ledger 'events\success-1\build.started.json'
    $completedPath = Join-Path $success.Ledger 'events\success-1\build.completed.json'
    Assert-True ([IO.File]::Exists($startedPath)) 'started event exists'
    Assert-True ([IO.File]::Exists($completedPath)) 'completed event exists'
    $startedEvent = Read-TestJson $startedPath
    $completedEvent = Read-TestJson $completedPath
    Assert-Equal $startedEvent.schema 'harbordock.build-started.v1' 'started event schema'
    Assert-Equal $completedEvent.status 'passed' 'completed event status'
    Assert-Equal $completedEvent.receipt_sha256 (Get-TestSha (Join-Path $success.Evidence 'runs\success-1\receipt.json')) 'completed event receipt hash'
    $registry = @(Get-HarborRegisteredCaches -LedgerRoot $success.Ledger)
    Assert-Equal $registry.Count 1 'one cache registered after build'
    Assert-Equal $registry[0].cache_id (Get-HarborCacheId $success.Target) 'cache id matches normalized target'
    Assert-True ([bool]$registry[0].exists) 'registered cache exists'
    $verify = @(Test-HarborEvidence -EvidenceRoot $success.Evidence -LedgerRoot $success.Ledger)
    Assert-True ($verify.Count -ge 3) 'evidence verification returns run and event rows'
    $failedVerify = @($verify | Where-Object { -not $_.passed })
    Assert-Equal $failedVerify.Count 0 'successful evidence verifies clean'

    $receipt2 = Invoke-HarborGuardedBuild -SourceRoot $success.Source -TargetDir $success.Target `
        -CargoArguments @('build', '--release', '--offline') -RustFlags @('-Cfoo', '-Cbar') `
        -RunId 'success-2' -EvidenceRoot $success.Evidence -CacheLedgerRoot $success.Ledger `
        -PeakCGiB ([decimal]0.1) -PeakFGiB ([decimal]0.2) `
        -CargoRunner $successRunner -AvailableBytesProvider $providerAlwaysLarge `
        -ProcessProbe { $true } -NowProvider $nowProvider -PassThru
    Assert-Equal $receipt2.snapshot.sha256 $newExeSha 'second snapshot captures previous build output'
    Assert-Equal (Get-TestSha $receipt.snapshot.snapshot_path) $oldExeSha 'first snapshot remains unchanged'
    $verify2 = @(Test-HarborEvidence -EvidenceRoot $success.Evidence -LedgerRoot $success.Ledger)
    Assert-Equal (@($verify2 | Where-Object { -not $_.passed }).Count) 0 'two runs verify clean'

    $failure = New-TestLayout 'failure'
    $failureOld = [Text.Encoding]::UTF8.GetBytes('stable-old-exe')
    $failureBroken = [Text.Encoding]::UTF8.GetBytes('corrupted-new-exe')
    Write-TestFile -Path $failure.Exe -Bytes $failureOld
    $failureOldSha = Get-TestSha $failure.Exe
    $failureRunner = {
        param([string[]]$Arguments, [ref]$ExitCode)
        [IO.File]::WriteAllBytes($failure.Exe, $failureBroken)
        $ExitCode.Value = 7
    }.GetNewClosure()
    $thrown = $null
    try {
        $null = Invoke-HarborGuardedBuild -SourceRoot $failure.Source -TargetDir $failure.Target `
            -CargoArguments @('build') -RustFlags @('-Cfoo') -RunId 'failed-1' `
            -EvidenceRoot $failure.Evidence -CacheLedgerRoot $failure.Ledger `
            -PeakCGiB ([decimal]0.1) -PeakFGiB ([decimal]0.1) `
            -CargoRunner $failureRunner -AvailableBytesProvider $providerAlwaysLarge `
            -ProcessProbe { $true } -NowProvider $nowProvider
    } catch {
        $thrown = $_
    }
    Assert-True ($null -ne $thrown -and [string]$thrown.Exception.Message -match 'exited with 7') 'nonzero cargo exit throws'
    $failureReceiptPath = Join-Path $failure.Evidence 'runs\failed-1\receipt.json'
    Assert-True ([IO.File]::Exists($failureReceiptPath)) 'failed build writes receipt'
    $failureReceipt = Read-TestJson $failureReceiptPath
    Assert-Equal $failureReceipt.status 'failed' 'failed build receipt status'
    Assert-Equal $failureReceipt.cargo_exit_code 7 'failed build receipt exit code'
    Assert-True ([string]$failureReceipt.error -match '7') 'failed build receipt carries error'
    Assert-Equal (Get-TestSha $failureReceipt.snapshot.snapshot_path) $failureOldSha 'failed build keeps old snapshot intact'
    Assert-Equal (Get-TestSha $failure.Exe) (Get-TestSha (Join-Path $failure.Target 'x86_64-pc-windows-msvc\release\HarborDock.exe')) 'failed build leaves actual output as produced'
    Assert-True (-not [IO.File]::Exists((Join-Path $failure.Ledger 'reservations\failed-1.json'))) 'reservation removed after failure'
    $failureVerify = @(Test-HarborEvidence -EvidenceRoot $failure.Evidence -LedgerRoot $failure.Ledger)
    Assert-Equal (@($failureVerify | Where-Object { -not $_.passed }).Count) 0 'failed build evidence still verifies structurally'

    $throwRunner = {
        param([string[]]$Arguments, [ref]$ExitCode)
        throw 'fake cargo runner exploded'
    }
    $throwCaught = $null
    try {
        $null = Invoke-HarborGuardedBuild -SourceRoot $failure.Source -TargetDir $failure.Target `
            -CargoArguments @('build') -RustFlags @('-Cfoo') -RunId 'failed-2' `
            -EvidenceRoot $failure.Evidence -CacheLedgerRoot $failure.Ledger `
            -PeakCGiB ([decimal]0.1) -PeakFGiB ([decimal]0.1) `
            -CargoRunner $throwRunner -AvailableBytesProvider $providerAlwaysLarge `
            -ProcessProbe { $true } -NowProvider $nowProvider
    } catch {
        $throwCaught = $_
    }
    Assert-True ($null -ne $throwCaught -and [string]$throwCaught.Exception.Message -match 'exploded') 'throwing cargo runner propagates'
    $throwReceipt = Read-TestJson (Join-Path $failure.Evidence 'runs\failed-2\receipt.json')
    Assert-Equal $throwReceipt.status 'failed' 'throwing cargo runner writes failed receipt'
    Assert-True ($null -eq $throwReceipt.cargo_exit_code) 'throwing cargo runner records null exit code'

    $fresh = New-TestLayout 'fresh'
    $freshRunner = {
        param([string[]]$Arguments, [ref]$ExitCode)
        [IO.File]::WriteAllBytes($fresh.Exe, [Text.Encoding]::UTF8.GetBytes('first-ever-build'))
        $ExitCode.Value = 0
    }.GetNewClosure()
    $freshReceipt = Invoke-HarborGuardedBuild -SourceRoot $fresh.Source -TargetDir $fresh.Target `
        -CargoArguments @('build') -RustFlags @('-Cfoo') -RunId 'fresh-1' `
        -EvidenceRoot $fresh.Evidence -CacheLedgerRoot $fresh.Ledger `
        -PeakCGiB ([decimal]0) -PeakFGiB ([decimal]0) `
        -CargoRunner $freshRunner -AvailableBytesProvider $providerAlwaysLarge `
        -ProcessProbe { $true } -NowProvider $nowProvider -PassThru
    Assert-Equal $freshReceipt.status 'passed' 'build without an old executable passes'
    Assert-True ($null -eq $freshReceipt.snapshot) 'build without an old executable has no snapshot'

    $budgetLayout = New-TestLayout 'budget'
    $budgetState = @{ Calls = 0 }
    $budgetRunner = {
        param([string[]]$Arguments, [ref]$ExitCode)
        $budgetState.Calls++
        $ExitCode.Value = 0
    }.GetNewClosure()
    Assert-Throws {
        Invoke-HarborGuardedBuild -SourceRoot $budgetLayout.Source -TargetDir $budgetLayout.Target `
            -CargoArguments @('build') -RustFlags @('-Cfoo') -RunId 'budget-1' `
            -EvidenceRoot $budgetLayout.Evidence -CacheLedgerRoot $budgetLayout.Ledger `
            -PeakCGiB ([decimal]1) -PeakFGiB ([decimal]1) `
            -CargoRunner $budgetRunner -AvailableBytesProvider { @{ C = [int64]60GB; F = [int64]500GB } } `
            -ProcessProbe { $true } -NowProvider $nowProvider
    } 'Disk budget exceeded' 'insufficient C free space is refused'
    Assert-Equal $budgetState.Calls 0 'budget refusal does not launch cargo'
    Assert-True (-not [IO.Directory]::Exists((Join-Path $budgetLayout.Evidence 'runs\budget-1'))) 'budget refusal leaves no claimed run'

    $reservationPath = Join-Path $budgetLayout.Ledger 'reservations\manual-active.json'
    $null = [IO.Directory]::CreateDirectory((Split-Path -Parent $reservationPath))
    $manualReservation = [pscustomobject]@{
        schema = 'harbordock.build-reservation.v1'
        run_id = 'manual-active'
        cache_id = 'cache-0000000000000000'
        target_dir = (Join-Path $budgetLayout.Base 'other-target')
        pid = $PID
        process_start_utc = [Diagnostics.Process]::GetCurrentProcess().StartTime.ToUniversalTime().ToString('o')
        created_utc = [datetime]::UtcNow.ToString('o')
        reserved_c_bytes = [int64](20GB)
        reserved_f_bytes = [int64]0
    }
    $manualJson = (ConvertTo-Json -InputObject $manualReservation -Depth 8) + "`n"
    [IO.File]::WriteAllText($reservationPath, $manualJson, [Text.UTF8Encoding]::new($false))
    Assert-Throws {
        Invoke-HarborGuardedBuild -SourceRoot $budgetLayout.Source -TargetDir $budgetLayout.Target `
            -CargoArguments @('build') -RustFlags @('-Cfoo') -RunId 'budget-2' `
            -EvidenceRoot $budgetLayout.Evidence -CacheLedgerRoot $budgetLayout.Ledger `
            -PeakCGiB ([decimal]1) -PeakFGiB ([decimal]1) `
            -CargoRunner $budgetRunner -AvailableBytesProvider { @{ C = [int64]80GB; F = [int64]500GB } } `
            -ProcessProbe { $true } -NowProvider $nowProvider
    } 'Disk budget exceeded' 'active reservations consume the shared budget'
    Assert-Equal (@(Get-HarborActiveReservations -LedgerRoot $budgetLayout.Ledger -ProcessProbe { $true }).Count) 1 'active reservation is visible'
    $null = Get-HarborActiveReservations -LedgerRoot $budgetLayout.Ledger -ProcessProbe { $false } -PruneStale
    Assert-True (-not [IO.File]::Exists($reservationPath)) 'stale reservation is pruned'

    $leaseLayout = New-TestLayout 'lease'
    $leaseCacheId = Get-HarborCacheId $leaseLayout.Target
    $leasePath = Join-Path $leaseLayout.Ledger ('leases\' + $leaseCacheId + '.lock')
    $null = [IO.Directory]::CreateDirectory((Split-Path -Parent $leasePath))
    $leaseStream = [IO.File]::Open($leasePath, [IO.FileMode]::OpenOrCreate, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
    $leaseCalls = 0
    try {
        Assert-Throws {
            Invoke-HarborGuardedBuild -SourceRoot $leaseLayout.Source -TargetDir $leaseLayout.Target `
                -CargoArguments @('build') -RustFlags @('-Cfoo') -RunId 'lease-1' `
                -EvidenceRoot $leaseLayout.Evidence -CacheLedgerRoot $leaseLayout.Ledger `
                -PeakCGiB ([decimal]1) -PeakFGiB ([decimal]1) `
                -CargoRunner { param([string[]]$Arguments, [ref]$ExitCode) $leaseCalls++; $ExitCode.Value = 0 } `
                -AvailableBytesProvider $providerAlwaysLarge -ProcessProbe { $true } -NowProvider $nowProvider
        } 'Exclusive lock is busy' 'same target lease is exclusive'
    } finally {
        $leaseStream.Dispose()
    }
    Assert-Equal $leaseCalls 0 'busy lease does not launch cargo'
    $leaseSuccess = Invoke-HarborGuardedBuild -SourceRoot $leaseLayout.Source -TargetDir $leaseLayout.Target `
        -CargoArguments @('build') -RustFlags @('-Cfoo') -RunId 'lease-2' `
        -EvidenceRoot $leaseLayout.Evidence -CacheLedgerRoot $leaseLayout.Ledger `
        -PeakCGiB ([decimal]1) -PeakFGiB ([decimal]1) `
        -CargoRunner { param([string[]]$Arguments, [ref]$ExitCode) [IO.File]::WriteAllBytes($leaseLayout.Exe, [byte[]](1, 2, 3)); $ExitCode.Value = 0 } `
        -AvailableBytesProvider $providerAlwaysLarge -ProcessProbe { $true } -NowProvider $nowProvider -PassThru
    Assert-Equal $leaseSuccess.status 'passed' 'lease is reusable after release'

    $cleanLayout = New-TestLayout 'clean'
    $cleanRunner = {
        param([string[]]$Arguments, [ref]$ExitCode)
        [IO.File]::WriteAllBytes($cleanLayout.Exe, [byte[]](9, 8, 7, 6))
        $ExitCode.Value = 0
    }.GetNewClosure()
    $cleanBuild = Invoke-HarborGuardedBuild -SourceRoot $cleanLayout.Source -TargetDir $cleanLayout.Target `
        -CargoArguments @('build') -RustFlags @('-Cfoo') -RunId 'clean-1' `
        -EvidenceRoot $cleanLayout.Evidence -CacheLedgerRoot $cleanLayout.Ledger `
        -PeakCGiB ([decimal]0) -PeakFGiB ([decimal]0) `
        -CargoRunner $cleanRunner -AvailableBytesProvider $providerAlwaysLarge `
        -ProcessProbe { $true } -NowProvider $nowProvider -PassThru
    Assert-Equal $cleanBuild.status 'passed' 'cache cleanup fixture built'
    $cleanCacheId = Get-HarborCacheId $cleanLayout.Target
    $cleanLease = Join-Path $cleanLayout.Ledger ('leases\' + $cleanCacheId + '.lock')
    $heldLease = [IO.File]::Open($cleanLease, [IO.FileMode]::OpenOrCreate, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
    try {
        Assert-Throws {
            Remove-HarborRegisteredCache -CacheId $cleanCacheId -SourceRoot $cleanLayout.Source `
                -EvidenceRoot $cleanLayout.Evidence -LedgerRoot $cleanLayout.Ledger
        } 'busy' 'cache cleanup refuses an active lease'
    } finally {
        $heldLease.Dispose()
    }
    Assert-True ([IO.Directory]::Exists($cleanLayout.Target)) 'cache survives refused cleanup'
    $cleanReceipt = Remove-HarborRegisteredCache -CacheId $cleanCacheId -SourceRoot $cleanLayout.Source `
        -EvidenceRoot $cleanLayout.Evidence -LedgerRoot $cleanLayout.Ledger
    Assert-True ([bool]$cleanReceipt.passed) 'registered cache cleanup passes'
    Assert-True (-not [IO.Directory]::Exists($cleanLayout.Target)) 'registered cache directory removed'
    $cleanupFiles = @(Get-ChildItem -LiteralPath (Join-Path $cleanLayout.Evidence 'cache-cleanups') -Filter '*.json')
    Assert-True ($cleanupFiles.Count -ge 1) 'cache cleanup writes a receipt'
    $cleanRegistry = @(Get-HarborRegisteredCaches -LedgerRoot $cleanLayout.Ledger)
    Assert-True (-not [bool]$cleanRegistry[0].exists) 'registration remains with exists false after cleanup'
    $cleanVerify = @(Test-HarborEvidence -EvidenceRoot $cleanLayout.Evidence -LedgerRoot $cleanLayout.Ledger)
    Assert-Equal (@($cleanVerify | Where-Object { -not $_.passed }).Count) 0 'evidence still verifies after cache cleanup'
    Assert-Throws {
        Remove-HarborRegisteredCache -CacheId $cleanCacheId -SourceRoot $cleanLayout.Source `
            -EvidenceRoot $cleanLayout.Evidence -LedgerRoot $cleanLayout.Ledger
    } 'does not exist' 'cleaning a missing cache fails'

    $wrapper = New-TestLayout 'wrapper'
    $wrapperTools = Join-Path $wrapper.Source 'tools'
    $null = [IO.Directory]::CreateDirectory($wrapperTools)
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'BuildGuard.psm1') -Destination (Join-Path $wrapperTools 'BuildGuard.psm1')
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'build-public.ps1') -Destination (Join-Path $wrapperTools 'build-public.ps1')
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'build-cache.ps1') -Destination (Join-Path $wrapperTools 'build-cache.ps1')
    $fakeBin = Join-Path $wrapper.Base 'bin'
    $null = [IO.Directory]::CreateDirectory($fakeBin)
    $fakeCargo = Join-Path $fakeBin 'cargo.cmd'
    $fakeCargoText = @'
@echo off
if "%CARGO_TARGET_DIR%"=="" exit /b 9
if "%HARBORDOCK_FAKE_CARGO_FAIL%"=="1" exit /b 3
if not exist "%CARGO_TARGET_DIR%\x86_64-pc-windows-msvc\release" mkdir "%CARGO_TARGET_DIR%\x86_64-pc-windows-msvc\release"
echo %* > "%CARGO_TARGET_DIR%\wrapper-args.txt"
echo cargo-stdout-marker
> "%CARGO_TARGET_DIR%\x86_64-pc-windows-msvc\release\HarborDock.exe" echo wrapper-built-exe
exit /b 0
'@
    [IO.File]::WriteAllText($fakeCargo, $fakeCargoText, [Text.ASCIIEncoding]::new())
    Write-TestFile -Path $wrapper.Exe -Bytes $oldExeBytes
    $wrapperOldSha = Get-TestSha $wrapper.Exe
    $savedPath = $env:PATH
    $savedTarget = $env:CARGO_TARGET_DIR
    $savedEvidence = $env:HARBORDOCK_EVIDENCE_ROOT
    $savedLedger = $env:HARBORDOCK_CACHE_LEDGER_ROOT
    $savedFakeFail = $env:HARBORDOCK_FAKE_CARGO_FAIL
    try {
        $env:PATH = $fakeBin + ';' + $savedPath
        $env:CARGO_TARGET_DIR = $wrapper.Target
        $env:HARBORDOCK_EVIDENCE_ROOT = $wrapper.Evidence
        $env:HARBORDOCK_CACHE_LEDGER_ROOT = $wrapper.Ledger
        $env:HARBORDOCK_FAKE_CARGO_FAIL = '0'
        $wrapperScript = Join-Path $wrapperTools 'build-public.ps1'
        $wrapperOutput = @(& $wrapperScript -Offline -RunId 'wrapper-1' -PeakCGiB 0 -PeakFGiB 0 `
            -EvidenceRoot $wrapper.Evidence -CacheLedgerRoot $wrapper.Ledger)
        $expectedExe = Join-Path $wrapper.Target 'x86_64-pc-windows-msvc\release\HarborDock.exe'
        $lastOutput = [string]$wrapperOutput[$wrapperOutput.Count - 1]
        Assert-Equal ([IO.Path]::GetFullPath($lastOutput).ToLowerInvariant()) ([IO.Path]::GetFullPath($expectedExe).ToLowerInvariant()) 'build-public stdout ends with executable path'
        Assert-True ($wrapperOutput -contains 'cargo-stdout-marker') 'build-public preserves cargo output before final path'
        $argsText = [IO.File]::ReadAllText((Join-Path $wrapper.Target 'wrapper-args.txt')).Trim()
        Assert-True ($argsText -match 'build --release --locked --target x86_64-pc-windows-msvc -p harbor-dock-preview --offline') 'build-public passes expected cargo arguments'
        $wrapperReceipt = Read-TestJson (Join-Path $wrapper.Evidence 'runs\wrapper-1\receipt.json')
        Assert-Equal $wrapperReceipt.status 'passed' 'build-public wrapper writes passing receipt'
        Assert-Equal $wrapperReceipt.snapshot.sha256 $wrapperOldSha 'build-public snapshots previous exe'
        $wrapperAfterSuccessSha = Get-TestSha $wrapper.Exe

        $env:HARBORDOCK_FAKE_CARGO_FAIL = '1'
        $badWrapperCaught = $null
        try {
            $null = & $wrapperScript -Offline -RunId 'wrapper-2' -PeakCGiB 0 -PeakFGiB 0 `
                -EvidenceRoot $wrapper.Evidence -CacheLedgerRoot $wrapper.Ledger
        } catch {
            $badWrapperCaught = $_
        }
        Assert-True ($null -ne $badWrapperCaught) 'build-public failure throws'
        $wrapperFailReceipt = Read-TestJson (Join-Path $wrapper.Evidence 'runs\wrapper-2\receipt.json')
        Assert-Equal $wrapperFailReceipt.status 'failed' 'build-public failure writes failed receipt'
        Assert-Equal (Get-TestSha $wrapper.Exe) $wrapperAfterSuccessSha 'failed build-public preserves previous exe'
        Assert-Equal (Get-TestSha $wrapperFailReceipt.snapshot.snapshot_path) $wrapperAfterSuccessSha 'failed build-public preserves snapshot'

        $shell = (Get-Process -Id $PID).Path
        $cacheScript = Join-Path $wrapperTools 'build-cache.ps1'
        $verifyOutput = @(& $shell -NoProfile -NonInteractive -File $cacheScript -Action Verify `
            -EvidenceRoot $wrapper.Evidence -CacheLedgerRoot $wrapper.Ledger -Json)
        Assert-Equal $LASTEXITCODE 0 'build-cache Verify exits zero'
        $verifyParsed = ($verifyOutput -join "`n") | ConvertFrom-Json
        $verifyRows = @($verifyParsed)
        Assert-True ($verifyRows.Count -ge 4) 'build-cache Verify emits evidence rows'
        Assert-Equal (@($verifyRows | Where-Object { -not $_.passed }).Count) 0 'build-cache Verify passes after wrapper runs'
        $statusOutput = @(& $shell -NoProfile -NonInteractive -File $cacheScript -Action Status `
            -EvidenceRoot $wrapper.Evidence -CacheLedgerRoot $wrapper.Ledger -Json)
        Assert-Equal $LASTEXITCODE 0 'build-cache Status exits zero'
        $statusParsed = ($statusOutput -join "`n") | ConvertFrom-Json
        $statusRows = @($statusParsed)
        $wrapperCacheId = Get-HarborCacheId $wrapper.Target
        Assert-True (@($statusRows | Where-Object { $_.cache_id -eq $wrapperCacheId }).Count -eq 1) 'build-cache Status lists wrapper target'
        $cleanOutput = @(& $shell -NoProfile -NonInteractive -File $cacheScript -Action Clean -CacheId $wrapperCacheId `
            -EvidenceRoot $wrapper.Evidence -CacheLedgerRoot $wrapper.Ledger -Json)
        Assert-Equal $LASTEXITCODE 0 'build-cache Clean exits zero'
        $cleanJson = ($cleanOutput -join "`n") | ConvertFrom-Json
        Assert-True ([bool]$cleanJson.passed) 'build-cache Clean reports passed'
        Assert-True (-not [IO.Directory]::Exists($wrapper.Target)) 'build-cache Clean removes target'
    } finally {
        $env:PATH = $savedPath
        $env:CARGO_TARGET_DIR = $savedTarget
        $env:HARBORDOCK_EVIDENCE_ROOT = $savedEvidence
        $env:HARBORDOCK_CACHE_LEDGER_ROOT = $savedLedger
        $env:HARBORDOCK_FAKE_CARGO_FAIL = $savedFakeFail
    }
} finally {
    Set-Location -LiteralPath $savedLocation
    if ($null -eq $savedRustFlags) {
        Remove-Item Env:CARGO_ENCODED_RUSTFLAGS -ErrorAction SilentlyContinue
    } else {
        $env:CARGO_ENCODED_RUSTFLAGS = $savedRustFlags
    }
    if ([IO.Directory]::Exists($script:TempRoot)) {
        Get-ChildItem -LiteralPath $script:TempRoot -Recurse -Force -ErrorAction SilentlyContinue |
            ForEach-Object { try { $_.Attributes = [IO.FileAttributes]::Normal } catch {} }
        Remove-Item -LiteralPath $script:TempRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
}

Write-Host ("BuildGuard tests: {0} passed, {1} failed" -f $script:Passed, $script:Failed)
if ($script:Failed -gt 0) {
    foreach ($failure in $script:Failures) { Write-Host "  - $failure" -ForegroundColor Red }
    exit 1
}
exit 0
