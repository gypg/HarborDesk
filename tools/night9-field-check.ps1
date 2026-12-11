#requires -Version 5.1
[CmdletBinding()]
param(
    [Parameter(Mandatory=$true, Position=0)][string]$ExtractedDirectory,
    [Parameter(Mandatory=$true, Position=1)][string]$OutputJson,
    [ValidateRange(1, 180)][int]$TimeoutSeconds = 60
)

$ErrorActionPreference = 'Stop'
$script:ExpectedVersion = 'HarborDesk Dock 0.6.0-preview.19'
$script:ExpectedExeSha256 = '8ab0a254e8eb5fabb873ab8364804a5408246dddeaa214c055146f9c635520d0'
$script:ProbeOrder = @(
    '--version',
    '--self-check',
    '--display-check',
    '--almanac-check',
    '--moments-check',
    '--recurring-check',
    '--calendar-check',
    '--clock-check',
    '--countdown-days-check',
    '--pomodoro-check',
    '--todo-check',
    '--weather-check'
)

function Assert-NoReparseAncestors {
    param([Parameter(Mandatory=$true)][string]$Path)

    $fullPath = [IO.Path]::GetFullPath($Path)
    $current = [IO.Path]::GetPathRoot($fullPath)
    if ([string]::IsNullOrEmpty($current)) { throw 'invalid_path' }
    $relative = $fullPath.Substring($current.Length)
    foreach ($part in ($relative -split '[\\/]')) {
        if ([string]::IsNullOrEmpty($part)) { continue }
        $current = Join-Path $current $part
        if ([IO.File]::Exists($current) -or [IO.Directory]::Exists($current)) {
            $item = Get-Item -LiteralPath $current -Force -ErrorAction Stop
            if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'reparse_path' }
        }
    }
}

function ConvertTo-WindowsCommandLineArgument {
    param([Parameter(Mandatory=$true)][AllowEmptyString()][string]$Value)

    $builder = New-Object System.Text.StringBuilder
    [void]$builder.Append('"')
    $slashes = 0
    foreach ($character in $Value.ToCharArray()) {
        if ($character -eq [char]92) {
            $slashes++
            continue
        }
        if ($character -eq [char]34) {
            if ($slashes -gt 0) { [void]$builder.Append([char]92, (2 * $slashes)) }
            [void]$builder.Append([char]92)
            [void]$builder.Append([char]34)
            $slashes = 0
            continue
        }
        if ($slashes -gt 0) { [void]$builder.Append([char]92, $slashes); $slashes = 0 }
        [void]$builder.Append($character)
    }
    if ($slashes -gt 0) { [void]$builder.Append([char]92, (2 * $slashes)) }
    [void]$builder.Append('"')
    $builder.ToString()
}

function Invoke-FieldProbe {
    param(
        [Parameter(Mandatory=$true)][string]$ExePath,
        [Parameter(Mandatory=$true)][string]$WorkingDirectory,
        [Parameter(Mandatory=$true)][string]$Argument,
        [Parameter(Mandatory=$true)][string]$ExpectedOutput,
        [Parameter(Mandatory=$true)][int]$Timeout,
        [Parameter(Mandatory=$true)][hashtable]$ChildEnvironment
    )

    $watch = [Diagnostics.Stopwatch]::StartNew()
    $process = $null
    $timedOut = $false
    $stopped = $true
    $startError = $false
    $outputMatched = $false
    $exitCode = $null
    try {
        $info = New-Object Diagnostics.ProcessStartInfo
        $info.FileName = $ExePath
        $info.Arguments = ConvertTo-WindowsCommandLineArgument $Argument
        $info.WorkingDirectory = $WorkingDirectory
        $info.UseShellExecute = $false
        $info.CreateNoWindow = $true
        $info.WindowStyle = [Diagnostics.ProcessWindowStyle]::Hidden
        $info.RedirectStandardOutput = $true
        $info.RedirectStandardError = $true
        $info.EnvironmentVariables.Clear()
        foreach ($name in $ChildEnvironment.Keys) {
            $info.EnvironmentVariables[[string]$name] = [string]$ChildEnvironment[$name]
        }

        $process = New-Object Diagnostics.Process
        $process.StartInfo = $info
        if (!$process.Start()) {
            $startError = $true
        } else {
            $stdoutTask = $process.StandardOutput.ReadToEndAsync()
            $stderrTask = $process.StandardError.ReadToEndAsync()
            if (!$process.WaitForExit($Timeout * 1000)) {
                $timedOut = $true
                try { $process.Kill() } catch { }
                [void]$process.WaitForExit(5000)
            }
            if (!$process.HasExited) {
                $stopped = $false
            } elseif (!$timedOut) {
                $remaining = [Math]::Max(0, ($Timeout * 1000) - [int]$watch.ElapsedMilliseconds)
                $tasks = [Threading.Tasks.Task[]]@($stdoutTask, $stderrTask)
                if ([Threading.Tasks.Task]::WaitAll($tasks, $remaining)) {
                    $stdout = [string]$stdoutTask.Result
                    $stderr = [string]$stderrTask.Result
                    if ($stdout.EndsWith("`r`n", [StringComparison]::Ordinal)) {
                        $stdout = $stdout.Substring(0, $stdout.Length - 2)
                    } elseif ($stdout.EndsWith("`n", [StringComparison]::Ordinal)) {
                        $stdout = $stdout.Substring(0, $stdout.Length - 1)
                    }
                    $stdout = $stdout.Replace("`r`n", "`n")
                    $exitCode = $process.ExitCode
                    $outputMatched = ($stdout -ceq $ExpectedOutput -and $stderr.Length -eq 0)
                } else {
                    $timedOut = $true
                    try { $process.Kill() } catch { }
                    [void]$process.WaitForExit(5000)
                    $stopped = $process.HasExited
                }
            }
        }
    } catch {
        $startError = $true
    } finally {
        if ($process) { $process.Dispose() }
        $watch.Stop()
    }

    [pscustomobject][ordered]@{
        ExitCode = $exitCode
        TimedOut = [bool]$timedOut
        Stopped = [bool]$stopped
        StartError = [bool]$startError
        OutputMatched = [bool]$outputMatched
        DurationMs = [int]$watch.ElapsedMilliseconds
    }
}

function Write-NewJsonReport {
    param([Parameter(Mandatory=$true)][string]$Path, [Parameter(Mandatory=$true)]$Report)

    $parent = [IO.Path]::GetDirectoryName($Path)
    $temporary = Join-Path $parent ('.' + [IO.Path]::GetFileName($Path) + '.' + [guid]::NewGuid().ToString('N') + '.tmp')
    $json = ConvertTo-Json -InputObject $Report -Depth 10
    $bytes = (New-Object Text.UTF8Encoding($false)).GetBytes($json + "`n")
    $stream = [IO.File]::Open($temporary, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
    try {
        $stream.Write($bytes, 0, $bytes.Length)
        $stream.Flush($true)
    } finally {
        $stream.Dispose()
    }
    try {
        # File.Move fails if the destination appeared meanwhile; an earlier report is never replaced.
        [IO.File]::Move($temporary, $Path)
    } catch {
        if ([IO.File]::Exists($temporary)) { [IO.File]::Delete($temporary) }
        throw
    }
}

function Get-FieldSha256([string]$LiteralPath) {
    # The .NET SHA256 implementation works on both hosts, including WinPS 5.1
    # started by an application with a reduced PSModulePath.
    $algorithm = [Security.Cryptography.SHA256]::Create()
    try {
        $stream = [IO.File]::OpenRead($LiteralPath)
        try { return [BitConverter]::ToString($algorithm.ComputeHash($stream)).Replace('-', '').ToLowerInvariant() }
        finally { $stream.Dispose() }
    } finally { $algorithm.Dispose() }
}

function Remove-FieldSandbox {
    param([Parameter(Mandatory=$true)][string]$Sandbox, [Parameter(Mandatory=$true)][string]$TempRoot)

    try {
        $rootItem = Get-Item -LiteralPath $TempRoot -Force -ErrorAction Stop
        $childItem = Get-Item -LiteralPath $Sandbox -Force -ErrorAction Stop
        $rootFull = [IO.Path]::GetFullPath($rootItem.FullName).TrimEnd([char[]]@([IO.Path]::DirectorySeparatorChar, [IO.Path]::AltDirectorySeparatorChar))
        $childFull = [IO.Path]::GetFullPath($childItem.FullName)
        $parentFull = [IO.Path]::GetDirectoryName($childFull).TrimEnd([char[]]@([IO.Path]::DirectorySeparatorChar, [IO.Path]::AltDirectorySeparatorChar))
        $safe = $rootItem.PSIsContainer -and !($rootItem.Attributes -band [IO.FileAttributes]::ReparsePoint) -and
            $childItem.PSIsContainer -and !($childItem.Attributes -band [IO.FileAttributes]::ReparsePoint) -and
            $childItem.Name -cmatch '^HarborDock-Night9-Field-[0-9a-f]{32}$' -and $parentFull -ceq $rootFull
        if (!$safe) { return $false }
        $hasReparseChild = @(Get-ChildItem -LiteralPath $childFull -Force -Recurse -ErrorAction Stop | Where-Object {
            $_.Attributes -band [IO.FileAttributes]::ReparsePoint
        }).Count -gt 0
        if ($hasReparseChild) { return $false }
        [IO.Directory]::Delete($childFull, $true)
        return $true
    } catch {
        return $false
    }
}

function Invoke-Night9FieldCheck {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory=$true)][string]$PackageDirectory,
        [Parameter(Mandatory=$true)][string]$ReportPath,
        [Parameter(Mandatory=$true)][int]$Timeout
    )

    $report = [ordered]@{
        schema_version = 1
        tool = 'HarborDesk Night9 .19 field check'
        expected_version = $script:ExpectedVersion
        generated_at_utc = [DateTime]::UtcNow.ToString('o')
        host_environment = [ordered]@{
            powershell_version = $PSVersionTable.PSVersion.ToString()
            powershell_edition = $PSVersionTable.PSEdition
            windows_build = [Environment]::OSVersion.Version.Build
            process_64bit = [Environment]::Is64BitProcess
        }
        status = 'FAIL'
        scope = [ordered]@{
            local_offline_checks = 'NOT_RUN'
            manual_device_checks = 'NOT_TESTED'
        }
        package_preflight = [ordered]@{
            status = 'NOT_RUN'
            version_matched = $false
            sha256_matched = $false
            failure_code = $null
        }
        isolated_environment = [ordered]@{
            appdata_isolated = $false
            localappdata_isolated = $false
            temp_isolated = $false
            parent_environment_unchanged = $true
            sandbox_removed = $false
        }
        timeout_seconds_per_probe = $Timeout
        offline_probes = @()
        manual_device_observations = @(
            [ordered]@{ name='physical_display_scaling_and_refresh'; status='NOT_TESTED' },
            [ordered]@{ name='physical_sleep_and_wake'; status='NOT_TESTED' },
            [ordered]@{ name='interactive_window_and_edge_placement'; status='NOT_TESTED' },
            [ordered]@{ name='third_party_notification_area_interaction'; status='NOT_TESTED' },
            [ordered]@{ name='wireless_hardware_success_paths'; status='NOT_TESTED' },
            [ordered]@{ name='normal_user_install_and_removal'; status='NOT_TESTED' }
        )
        failure_code = $null
    }

    $fullReportPath = $null
    $reportPathSafe = $false
    $sandbox = $null
    $tempRoot = $null
    $sandboxReady = $false
    $allProbesStopped = $true
    $stage = 'output_path'

    try {
        if ([string]::IsNullOrWhiteSpace($ReportPath) -or [IO.Path]::GetExtension($ReportPath) -ine '.json') {
            throw 'invalid_output_path'
        }
        $fullReportPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($ReportPath)
        if ([IO.File]::Exists($fullReportPath) -or [IO.Directory]::Exists($fullReportPath)) {
            throw 'output_already_exists'
        }
        $reportParent = [IO.Path]::GetDirectoryName($fullReportPath)
        if (![IO.Directory]::Exists($reportParent)) { throw 'output_parent_missing' }
        Assert-NoReparseAncestors -Path $reportParent

        $stage = 'package'
        if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) { throw 'windows_required' }
        if ([string]::IsNullOrWhiteSpace($PackageDirectory)) { throw 'package_directory_required' }
        $packageItem = Get-Item -LiteralPath $PackageDirectory -Force -ErrorAction Stop
        if (!$packageItem.PSIsContainer -or ($packageItem.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'package_directory_invalid'
        }
        $packageRoot = [IO.Path]::GetFullPath($packageItem.FullName)
        Assert-NoReparseAncestors -Path $packageRoot
        $rootPrefix = $packageRoot.TrimEnd([char[]]@([IO.Path]::DirectorySeparatorChar, [IO.Path]::AltDirectorySeparatorChar)) + [IO.Path]::DirectorySeparatorChar
        if ($fullReportPath.StartsWith($rootPrefix, [StringComparison]::OrdinalIgnoreCase) -or
            $fullReportPath.Equals($packageRoot, [StringComparison]::OrdinalIgnoreCase)) {
            throw 'report_must_be_outside_package'
        }
        $reportPathSafe = $true

        $exePath = Join-Path $packageRoot 'HarborDock.exe'
        $docsPath = Join-Path $packageRoot 'docs'
        $proofPath = Join-Path $docsPath 'verification.json'
        foreach ($path in @($exePath, $proofPath)) {
            $item = Get-Item -LiteralPath $path -Force -ErrorAction Stop
            if ($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
                throw 'package_file_invalid'
            }
            Assert-NoReparseAncestors -Path $path
        }
        $docsItem = Get-Item -LiteralPath $docsPath -Force -ErrorAction Stop
        if (!$docsItem.PSIsContainer -or ($docsItem.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'package_docs_invalid'
        }
        $exeItem = Get-Item -LiteralPath $exePath -Force -ErrorAction Stop
        if ($exeItem.Length -le 0 -or $exeItem.Length -gt 256MB) { throw 'exe_size_invalid' }
        $proofItem = Get-Item -LiteralPath $proofPath -Force -ErrorAction Stop
        if ($proofItem.Length -le 0 -or $proofItem.Length -gt 2MB) { throw 'verification_size_invalid' }

        $stage = 'preflight'
        $proof = [IO.File]::ReadAllText($proofPath, [Text.Encoding]::UTF8) | ConvertFrom-Json -ErrorAction Stop
        if ([string]$proof.version -cne $script:ExpectedVersion) {
            $report.package_preflight.failure_code = 'version_mismatch'
            throw 'version_mismatch'
        }
        $report.package_preflight.version_matched = $true
        if ([string]$proof.binary_sha256 -cnotmatch '^[a-fA-F0-9]{64}$') {
            $report.package_preflight.failure_code = 'invalid_sha256_record'
            throw 'invalid_sha256_record'
        }
        $expectedHash = ([string]$proof.binary_sha256).ToLowerInvariant()
        if ($expectedHash -cne $script:ExpectedExeSha256) {
            $report.package_preflight.failure_code = 'not_the_qualified_exe'
            throw 'not_the_qualified_exe'
        }
        $actualHash = Get-FieldSha256 $exePath
        if ($expectedHash -cne $actualHash) {
            $report.package_preflight.failure_code = 'exe_sha256_mismatch'
            throw 'exe_sha256_mismatch'
        }
        $report.package_preflight.sha256_matched = $true
        $report.package_preflight.exe_sha256 = $actualHash

        $cliChecks = $proof.cli_checks
        if ($null -eq $cliChecks) {
            $report.package_preflight.failure_code = 'offline_probe_record_missing'
            throw 'offline_probe_record_missing'
        }
        $specs = New-Object 'System.Collections.Generic.List[object]'
        foreach ($argument in $script:ProbeOrder) {
            $property = $cliChecks.PSObject.Properties[$argument]
            if ($null -eq $property) {
                $report.package_preflight.failure_code = 'offline_probe_record_incomplete'
                throw 'offline_probe_record_incomplete'
            }
            $expectedOutput = [string]$property.Value
            if ([string]::IsNullOrEmpty($expectedOutput) -or $expectedOutput.Length -gt 512 -or
                $expectedOutput -match '[\x00-\x1f\x7f]') {
                $report.package_preflight.failure_code = 'offline_probe_record_invalid'
                throw 'offline_probe_record_invalid'
            }
            if ($argument -ceq '--version') {
                if ($expectedOutput -cne $script:ExpectedVersion) {
                    $report.package_preflight.failure_code = 'version_probe_record_mismatch'
                    throw 'version_probe_record_mismatch'
                }
            } elseif (!$expectedOutput.StartsWith('PASS ', [StringComparison]::Ordinal)) {
                $report.package_preflight.failure_code = 'offline_probe_record_invalid'
                throw 'offline_probe_record_invalid'
            }
            [void]$specs.Add([pscustomobject]@{ Argument=$argument; Expected=$expectedOutput })
        }
        $report.package_preflight.status = 'PASS'

        $stage = 'sandbox'
        $tempRoot = [IO.Path]::GetFullPath([IO.Path]::GetTempPath())
        Assert-NoReparseAncestors -Path $tempRoot
        $tempRootItem = Get-Item -LiteralPath $tempRoot -Force -ErrorAction Stop
        if (!$tempRootItem.PSIsContainer -or ($tempRootItem.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'temp_root_invalid'
        }
        $tempRoot = [IO.Path]::GetFullPath($tempRootItem.FullName).TrimEnd([char[]]@([IO.Path]::DirectorySeparatorChar, [IO.Path]::AltDirectorySeparatorChar))
        $sandbox = Join-Path $tempRoot ('HarborDock-Night9-Field-' + [guid]::NewGuid().ToString('N'))
        if ([IO.Directory]::Exists($sandbox) -or [IO.File]::Exists($sandbox)) { throw 'sandbox_collision' }
        [void][IO.Directory]::CreateDirectory($sandbox)
        $sandboxItem = Get-Item -LiteralPath $sandbox -Force -ErrorAction Stop
        $sandboxParent = [IO.Path]::GetDirectoryName([IO.Path]::GetFullPath($sandboxItem.FullName)).TrimEnd([char[]]@([IO.Path]::DirectorySeparatorChar, [IO.Path]::AltDirectorySeparatorChar))
        if (!$sandboxItem.PSIsContainer -or ($sandboxItem.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
            $sandboxItem.Name -cnotmatch '^HarborDock-Night9-Field-[0-9a-f]{32}$' -or $sandboxParent -cne $tempRoot) {
            throw 'sandbox_path_invalid'
        }
        $sandboxReady = $true
        foreach ($name in @('profile', 'roaming', 'local', 'temp')) {
            [void][IO.Directory]::CreateDirectory((Join-Path $sandbox $name))
        }
        $profile = Join-Path $sandbox 'profile'
        $roaming = Join-Path $sandbox 'roaming'
        $local = Join-Path $sandbox 'local'
        $temp = Join-Path $sandbox 'temp'
        $systemRoot = [Environment]::GetEnvironmentVariable('SystemRoot')
        if ([string]::IsNullOrEmpty($systemRoot)) { throw 'system_root_missing' }
        $systemDrive = [IO.Path]::GetPathRoot($systemRoot).TrimEnd([IO.Path]::DirectorySeparatorChar)
        $homeDrive = [IO.Path]::GetPathRoot($profile).TrimEnd([IO.Path]::DirectorySeparatorChar)
        $homePath = '\' + $profile.Substring([IO.Path]::GetPathRoot($profile).Length).Replace('/', '\')
        $childEnvironment = @{
            SystemRoot = $systemRoot
            WINDIR = $systemRoot
            SystemDrive = $systemDrive
            PATH = (Join-Path $systemRoot 'System32') + ';' + $systemRoot
            COMSPEC = Join-Path $systemRoot 'System32\cmd.exe'
            OS = 'Windows_NT'
            USERPROFILE = $profile
            HOME = $profile
            HOMEDRIVE = $homeDrive
            HOMEPATH = $homePath
            APPDATA = $roaming
            LOCALAPPDATA = $local
            TEMP = $temp
            TMP = $temp
            PROCESSOR_ARCHITECTURE = 'AMD64'
        }
        $report.isolated_environment.appdata_isolated = ($childEnvironment.APPDATA -ceq $roaming)
        $report.isolated_environment.localappdata_isolated = ($childEnvironment.LOCALAPPDATA -ceq $local)
        $report.isolated_environment.temp_isolated = ($childEnvironment.TEMP -ceq $temp -and $childEnvironment.TMP -ceq $temp)
        if (!$report.isolated_environment.appdata_isolated -or !$report.isolated_environment.localappdata_isolated -or
            !$report.isolated_environment.temp_isolated) { throw 'sandbox_environment_invalid' }

        $stage = 'cli_probes'
        $probeResults = New-Object 'System.Collections.Generic.List[object]'
        for ($index = 0; $index -lt $specs.Count; $index++) {
            $spec = $specs[$index]
            $result = Invoke-FieldProbe -ExePath $exePath -WorkingDirectory $packageRoot -Argument $spec.Argument `
                -ExpectedOutput $spec.Expected -Timeout $Timeout -ChildEnvironment $childEnvironment
            $passed = (!$result.StartError -and !$result.TimedOut -and $result.Stopped -and
                $result.ExitCode -eq 0 -and $result.OutputMatched)
            [void]$probeResults.Add([pscustomobject][ordered]@{
                argument = $spec.Argument
                status = if ($passed) { 'PASS' } else { 'FAIL' }
                exit_code = $result.ExitCode
                timed_out = [bool]$result.TimedOut
                stopped = [bool]$result.Stopped
                output_matched = [bool]$result.OutputMatched
                duration_ms = $result.DurationMs
            })
            if (!$result.Stopped) {
                $allProbesStopped = $false
                for ($rest = $index + 1; $rest -lt $specs.Count; $rest++) {
                    [void]$probeResults.Add([pscustomobject][ordered]@{
                        argument = $specs[$rest].Argument
                        status = 'NOT_RUN'
                        exit_code = $null
                        timed_out = $false
                        stopped = $false
                        output_matched = $false
                        duration_ms = 0
                    })
                }
                break
            }
        }
        $report.offline_probes = @($probeResults.ToArray())
        $allPassed = ($probeResults.Count -eq $specs.Count -and @($probeResults | Where-Object { $_.status -ne 'PASS' }).Count -eq 0)
        $report.scope.local_offline_checks = if ($allPassed) { 'PASS' } else { 'FAIL' }
        if (!$allPassed) { $report.failure_code = 'offline_probe_failed' }
    } catch {
        if ([string]::IsNullOrEmpty([string]$report.failure_code)) {
            switch ($stage) {
                'output_path' { $report.failure_code = 'output_path_invalid_or_already_exists' }
                'package' { $report.failure_code = 'package_preflight_failed' }
                'preflight' { $report.failure_code = 'verification_preflight_failed' }
                'sandbox' { $report.failure_code = 'isolated_environment_setup_failed' }
                'cli_probes' { $report.failure_code = 'offline_probe_runner_failed' }
                default { $report.failure_code = 'field_check_failed' }
            }
        }
        if ($report.package_preflight.status -eq 'NOT_RUN') { $report.package_preflight.status = 'FAIL' }
        if ($report.scope.local_offline_checks -eq 'NOT_RUN') { $report.scope.local_offline_checks = 'FAIL' }
    } finally {
        $report.isolated_environment.parent_environment_unchanged = $true
        if ($sandboxReady -and $sandbox -and $tempRoot -and $allProbesStopped) {
            $report.isolated_environment.sandbox_removed = Remove-FieldSandbox -Sandbox $sandbox -TempRoot $tempRoot
        }
    }

    if ($report.scope.local_offline_checks -eq 'PASS' -and $report.package_preflight.status -eq 'PASS' -and
        $report.isolated_environment.sandbox_removed) {
        $report.status = 'LOCAL_OFFLINE_PASS'
    } else {
        $report.status = 'FAIL'
        if ([string]::IsNullOrEmpty([string]$report.failure_code)) { $report.failure_code = 'one_or_more_checks_failed' }
    }

    if ($reportPathSafe) {
        Write-NewJsonReport -Path $fullReportPath -Report ([pscustomobject]$report)
    } else {
        throw 'report_path_not_safe'
    }
    [pscustomobject]$report
}

if ($MyInvocation.InvocationName -ne '.') {
    try {
        $result = Invoke-Night9FieldCheck -PackageDirectory $ExtractedDirectory -ReportPath $OutputJson -Timeout $TimeoutSeconds
        [Console]::WriteLine(('Local offline checks: {0}; manual/device checks: {1}.' -f $result.scope.local_offline_checks, $result.scope.manual_device_checks))
        if ($result.status -ne 'LOCAL_OFFLINE_PASS') { exit 1 }
        exit 0
    } catch {
        [Console]::Error.WriteLine('Night9 field check failed. An existing JSON report was left unchanged.')
        exit 2
    }
}
