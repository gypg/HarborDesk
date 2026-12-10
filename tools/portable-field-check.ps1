#requires -Version 5.1
[CmdletBinding()]
param(
    [Parameter(Position=0)][string]$PortableDirectory,
    [Parameter(Position=1)][string]$OutputJson,
    [ValidateRange(5, 120)][int]$TimeoutSeconds = 60,
    [switch]$DevelopmentBaseline
)

$ErrorActionPreference = 'Stop'
$script:ExpectedVersion = 'HarborDesk Dock 0.6.0-preview.8'
$script:ExpectedSha256 = 'b3dcb8e86a04372d4c574738daf151cba325391daefd04e919286e6b74ba2a06'

function Get-FieldHostInfo {
    $build = $null
    try {
        $current = Get-ItemProperty -LiteralPath 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion' -ErrorAction Stop
        $rawBuild = if ($current.CurrentBuildNumber) { $current.CurrentBuildNumber } else { $current.CurrentBuild }
        $parsed = 0
        if ([int]::TryParse([string]$rawBuild, [ref]$parsed)) { $build = $parsed }
    } catch { }

    $architecture = 'unknown'
    try {
        $processor = Get-WmiObject -Class Win32_Processor -Property Architecture -ErrorAction Stop | Select-Object -First 1
        switch ([int]$processor.Architecture) {
            9 { $architecture = 'x64' }
            12 { $architecture = 'ARM64' }
            0 { $architecture = 'x86' }
            default { $architecture = "unknown-$($processor.Architecture)" }
        }
    } catch {
        if ([Environment]::Is64BitOperatingSystem) { $architecture = '64-bit-unknown' }
        else { $architecture = 'x86' }
    }

    $productType = 'unknown'
    try {
        $operatingSystem = Get-WmiObject -Class Win32_OperatingSystem -Property ProductType -ErrorAction Stop | Select-Object -First 1
        switch ([int]$operatingSystem.ProductType) {
            1 { $productType = 'workstation' }
            2 { $productType = 'domain_controller' }
            3 { $productType = 'server' }
            default { $productType = "unknown-$($operatingSystem.ProductType)" }
        }
    } catch { }

    $elevated = $false
    try {
        $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
        $principal = [Security.Principal.WindowsPrincipal]::new($identity)
        $elevated = $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
    } catch { }

    [pscustomobject][ordered]@{
        os_family = 'Windows'
        build = $build
        architecture = $architecture
        product_type = $productType
        elevated = [bool]$elevated
    }
}

function Assert-NoFieldReparseAncestors {
    param([Parameter(Mandatory)][string]$Path)

    $fullPath = [IO.Path]::GetFullPath($Path)
    $current = [IO.Path]::GetPathRoot($fullPath)
    if (!$current) { throw 'Path has no supported filesystem root.' }
    $relative = $fullPath.Substring($current.Length)
    foreach ($part in ($relative -split '[\\/]')) {
        if (!$part) { continue }
        $current = Join-Path $current $part
        if ([IO.File]::Exists($current) -or [IO.Directory]::Exists($current)) {
            $item = Get-Item -LiteralPath $current -Force -ErrorAction Stop
            if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Reparse-point paths are not accepted.' }
        }
    }
}

function ConvertTo-WindowsCommandLineArgument {
    param([Parameter(Mandatory)][AllowEmptyString()][string]$Value)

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

function Invoke-FieldCheckProcess {
    param(
        [Parameter(Mandatory)][string]$FilePath,
        [Parameter(Mandatory)][string[]]$ArgumentList,
        [Parameter(Mandatory)][AllowEmptyString()][string]$ExpectedOutput,
        [Parameter(Mandatory)][ValidateRange(1, 120)][int]$TimeoutSeconds,
        [Parameter(Mandatory)][hashtable]$EnvironmentOverrides
    )

    $watch = [Diagnostics.Stopwatch]::StartNew()
    $process = $null
    $timedOut = $false
    $startError = $false
    $stdout = ''
    $stderr = ''
    $exitCode = $null
    try {
        $info = New-Object Diagnostics.ProcessStartInfo
        $info.FileName = $FilePath
        $info.Arguments = (($ArgumentList | ForEach-Object { ConvertTo-WindowsCommandLineArgument ([string]$_) }) -join ' ')
        $info.WorkingDirectory = [IO.Path]::GetDirectoryName($FilePath)
        $info.UseShellExecute = $false
        $info.CreateNoWindow = $true
        $info.WindowStyle = [Diagnostics.ProcessWindowStyle]::Hidden
        $info.RedirectStandardOutput = $true
        $info.RedirectStandardError = $true
        $info.EnvironmentVariables.Clear()
        foreach ($name in $EnvironmentOverrides.Keys) {
            $info.EnvironmentVariables[[string]$name] = [string]$EnvironmentOverrides[$name]
        }

        $process = New-Object Diagnostics.Process
        $process.StartInfo = $info
        if (!$process.Start()) { $startError = $true }
        else {
            $stdoutTask = $process.StandardOutput.ReadToEndAsync()
            $stderrTask = $process.StandardError.ReadToEndAsync()
            if (!$process.WaitForExit($TimeoutSeconds * 1000)) {
                $timedOut = $true
                try { $process.Kill() } catch { }
                [void]$process.WaitForExit(5000)
            }
            if (!$process.HasExited) {
                return [pscustomobject]@{ ExitCode=$null; TimedOut=$true; Stopped=$false; OutputMatched=$false; DurationMs=[int]$watch.ElapsedMilliseconds; StartError=$false }
            }
            if (!$timedOut) {
                $remainingMs = [Math]::Max(0, ($TimeoutSeconds * 1000) - [int]$watch.ElapsedMilliseconds)
                $readTasks = [Threading.Tasks.Task[]]@($stdoutTask, $stderrTask)
                if (![Threading.Tasks.Task]::WaitAll($readTasks, $remainingMs)) {
                    $timedOut = $true
                    try { $process.Kill() } catch { }
                } else {
                    $stdout = $stdoutTask.Result -replace "`r`n", "`n"
                    $stderr = $stderrTask.Result -replace "`r`n", "`n"
                    $exitCode = $process.ExitCode
                }
            }
        }
    } catch {
        $startError = $true
    } finally {
        if ($process) { $process.Dispose() }
        $watch.Stop()
    }

    # The only output retained by the report is a Boolean match; process text can contain paths.
    if ($stdout.EndsWith("`n", [StringComparison]::Ordinal)) { $stdout = $stdout.Substring(0, $stdout.Length - 1) }
    [pscustomobject]@{
        ExitCode = $exitCode
        TimedOut = $timedOut
        Stopped = $true
        OutputMatched = (!$startError -and $stdout -ceq $ExpectedOutput -and $stderr.Length -eq 0)
        DurationMs = [int]$watch.ElapsedMilliseconds
        StartError = $startError
    }
}

function Write-FieldReport {
    param([Parameter(Mandatory)][string]$Path, [Parameter(Mandatory)]$Report)

    $parent = [IO.Path]::GetDirectoryName($Path)
    $tempPath = Join-Path $parent ('.' + [IO.Path]::GetFileName($Path) + '.' + [guid]::NewGuid().ToString('N') + '.tmp')
    $json = ConvertTo-Json -InputObject $Report -Depth 8
    $bytes = (New-Object Text.UTF8Encoding($false)).GetBytes($json + "`n")
    $stream = [IO.File]::Open($tempPath, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
    try { $stream.Write($bytes, 0, $bytes.Length); $stream.Flush($true) } finally { $stream.Dispose() }
    try { [IO.File]::Move($tempPath, $Path) } catch { if ([IO.File]::Exists($tempPath)) { [IO.File]::Delete($tempPath) }; throw }
}

function Invoke-PortableFieldCheck {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$PortableDirectory,
        [Parameter(Mandatory)][string]$OutputJson,
        [Parameter(Mandatory)][ValidateRange(5, 120)][int]$TimeoutSeconds,
        [switch]$DevelopmentBaseline
    )

    $hostInfo = Get-FieldHostInfo
    $fieldEligible = (!$DevelopmentBaseline -and $hostInfo.build -ge 22000 -and $hostInfo.architecture -ceq 'x64' -and $hostInfo.product_type -ceq 'workstation' -and !$hostInfo.elevated)
    $checks = New-Object 'System.Collections.Generic.List[object]'
    $report = [ordered]@{
        schema_version = 1
        tool = 'HarborDesk portable field check'
        package_version_expected = $script:ExpectedVersion
        package_sha256_expected = $script:ExpectedSha256
        generated_at_utc = [DateTime]::UtcNow.ToString('o')
        host = $hostInfo
        target_host = if ($DevelopmentBaseline) { 'Windows 10 x64 development baseline; not Win11 field acceptance' } else { 'Windows 11 x64 field acceptance' }
        field_eligible = [bool]$fieldEligible
        development_baseline = [bool]$DevelopmentBaseline
        timeout_seconds_per_check = $TimeoutSeconds
        status = 'FAIL'
        preflight = [ordered]@{ status='FAIL'; version_matched=$false; sha256_matched=$false; reason='not_started' }
        checks = @()
        field_observations = [ordered]@{
            mixed_dpi_physical_displays = 'NOT_TESTED'
            high_refresh_hardware = 'NOT_TESTED'
            real_system_sleep_wake = 'NOT_TESTED'
            third_party_notification_area_apps = 'NOT_TESTED'
        }
    }

    $outputPath = $null
    $sandbox = $null
    $sandboxRoot = $null
    $sandboxCreated = $false
    $reportPathSafe = $false
    try {
        if ([string]::IsNullOrWhiteSpace($OutputJson) -or [IO.Path]::GetExtension($OutputJson) -ine '.json') {
            throw 'Output must be a new .json file path.'
        }
        $outputPath = [IO.Path]::GetFullPath($OutputJson)
        if ([IO.File]::Exists($outputPath) -or [IO.Directory]::Exists($outputPath)) { throw 'Output JSON already exists.' }
        $outputParent = [IO.Path]::GetDirectoryName($outputPath)
        if (![IO.Directory]::Exists($outputParent)) { throw 'Output parent directory does not exist.' }
        Assert-NoFieldReparseAncestors -Path $outputParent

        if ([string]::IsNullOrWhiteSpace($PortableDirectory)) { throw 'Supply an extracted .8 portable directory; ZIP input is not supported.' }
        $rootItem = Get-Item -LiteralPath $PortableDirectory -Force -ErrorAction Stop
        if (!$rootItem.PSIsContainer -or ($rootItem.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'Portable input must be a regular extracted directory.'
        }
        $root = [IO.Path]::GetFullPath($rootItem.FullName)
        Assert-NoFieldReparseAncestors -Path $root
        $rootPrefix = $root.TrimEnd([IO.Path]::DirectorySeparatorChar, [IO.Path]::AltDirectorySeparatorChar) + [IO.Path]::DirectorySeparatorChar
        if ($outputPath.StartsWith($rootPrefix, [StringComparison]::OrdinalIgnoreCase)) {
            throw 'Output JSON must be outside the portable package directory.'
        }
        $reportPathSafe = $true

        $buildMatches = if ($DevelopmentBaseline) { $hostInfo.build -ge 10240 -and $hostInfo.build -lt 22000 } else { $hostInfo.build -ge 22000 }
        if (!$buildMatches -or $hostInfo.architecture -cne 'x64' -or $hostInfo.product_type -cne 'workstation' -or $hostInfo.elevated) {
            $report.preflight.reason = if ($DevelopmentBaseline) { 'host_must_be_windows_10_x64_and_unelevated' } else { 'host_must_be_windows_11_x64_and_unelevated' }
            if ($DevelopmentBaseline) { throw 'Development baseline requires a Windows 10 x64, unelevated host.' }
            throw 'Field acceptance requires a Windows 11 x64, unelevated host.'
        }

        $exePath = Join-Path $root 'HarborDock.exe'
        $proofPath = Join-Path $root 'docs\verification.json'
        $docsPath = Join-Path $root 'docs'
        foreach ($path in @($exePath, $proofPath)) {
            $item = Get-Item -LiteralPath $path -Force -ErrorAction Stop
            if ($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
                throw 'Portable EXE and verification record must be regular files.'
            }
        }
        $docsItem = Get-Item -LiteralPath $docsPath -Force -ErrorAction Stop
        if (!$docsItem.PSIsContainer -or ($docsItem.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'Portable verification directory must be a regular directory.'
        }

        $proof = Get-Content -LiteralPath $proofPath -Raw -Encoding UTF8 | ConvertFrom-Json -ErrorAction Stop
        $versionMatched = ([string]$proof.version -ceq $script:ExpectedVersion)
        $metadataHashMatched = ([string]$proof.binary_sha256 -ceq $script:ExpectedSha256)
        $exeItem = Get-Item -LiteralPath $exePath -Force -ErrorAction Stop
        if ($exeItem.Length -le 0 -or $exeItem.Length -gt 256MB) { throw 'Portable EXE has an invalid file size.' }
        $exeItem = Get-Item -LiteralPath $exePath -Force -ErrorAction Stop
        if ($exeItem.Length -le 0 -or $exeItem.Length -gt 256MB) { throw 'Portable EXE has an invalid file size.' }
        $actualHash = (Get-FileHash -LiteralPath $exePath -Algorithm SHA256 -ErrorAction Stop).Hash.ToLowerInvariant()
        $hashMatched = $metadataHashMatched -and ($actualHash -ceq $script:ExpectedSha256)
        $report.preflight.version_matched = $versionMatched
        $report.preflight.sha256_matched = $hashMatched
        if (!$versionMatched -or !$hashMatched) {
            $report.preflight.reason = 'sealed_version_or_sha256_mismatch'
            throw 'The extracted EXE does not match the sealed .8 version and SHA-256.'
        }

        $tempRootPath = [IO.Path]::GetFullPath([IO.Path]::GetTempPath())
        Assert-NoFieldReparseAncestors -Path $tempRootPath
        $tempRootItem = Get-Item -LiteralPath $tempRootPath -Force -ErrorAction Stop
        if (!$tempRootItem.PSIsContainer -or ($tempRootItem.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'Temporary root must be a regular directory, not a reparse point.'
        }
        $sandboxRoot = [IO.Path]::GetFullPath($tempRootItem.FullName).TrimEnd([IO.Path]::DirectorySeparatorChar, [IO.Path]::AltDirectorySeparatorChar)
        $sandbox = Join-Path $sandboxRoot ('HarborDesk-FieldCheck-' + [guid]::NewGuid().ToString('N'))
        if ([IO.Directory]::Exists($sandbox) -or [IO.File]::Exists($sandbox)) { throw 'Temporary workspace name collision.' }
        [void][IO.Directory]::CreateDirectory($sandbox)
        $sandboxCreated = $true
        $sandboxItem = Get-Item -LiteralPath $sandbox -Force -ErrorAction Stop
        if (!$sandboxItem.PSIsContainer -or ($sandboxItem.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
            $sandboxItem.Name -cnotmatch '^HarborDesk-FieldCheck-[0-9a-f]{32}$' -or
            [IO.Path]::GetDirectoryName([IO.Path]::GetFullPath($sandboxItem.FullName)).TrimEnd([IO.Path]::DirectorySeparatorChar, [IO.Path]::AltDirectorySeparatorChar) -cne $sandboxRoot) {
            throw 'Created temporary workspace failed path and reparse-point checks.'
        }
        foreach ($name in @('profile', 'local', 'roaming', 'temp')) { [void][IO.Directory]::CreateDirectory((Join-Path $sandbox $name)) }
        $stagedExe = Join-Path $sandbox 'HarborDock.exe'
        $sourceStream = [IO.File]::Open($exePath, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
        try {
            $targetStream = [IO.File]::Open($stagedExe, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
            try { $sourceStream.CopyTo($targetStream); $targetStream.Flush($true) } finally { $targetStream.Dispose() }
        } finally { $sourceStream.Dispose() }
        $stagedHash = (Get-FileHash -LiteralPath $stagedExe -Algorithm SHA256 -ErrorAction Stop).Hash.ToLowerInvariant()
        if ($stagedHash -cne $script:ExpectedSha256) { throw 'Staged EXE SHA-256 mismatch.' }

        $envMap = @{
            SystemRoot = $env:SystemRoot
            WINDIR = $env:SystemRoot
            SystemDrive = [IO.Path]::GetPathRoot($env:SystemRoot).TrimEnd('\')
            PATH = (Join-Path $env:SystemRoot 'System32') + ';' + $env:SystemRoot
            COMSPEC = Join-Path $env:SystemRoot 'System32\cmd.exe'
            OS = 'Windows_NT'
            USERPROFILE = Join-Path $sandbox 'profile'
            HOME = Join-Path $sandbox 'profile'
            HOMEDRIVE = [IO.Path]::GetPathRoot($sandbox).TrimEnd('\')
            HOMEPATH = $sandbox.Substring([IO.Path]::GetPathRoot($sandbox).Length - 1)
            APPDATA = Join-Path $sandbox 'roaming'
            LOCALAPPDATA = Join-Path $sandbox 'local'
            TEMP = Join-Path $sandbox 'temp'
            TMP = Join-Path $sandbox 'temp'
            PROCESSOR_ARCHITECTURE = 'AMD64'
            NUMBER_OF_PROCESSORS = [string]$env:NUMBER_OF_PROCESSORS
        }

        $specs = @(
            [pscustomobject]@{ Name='version'; Arg='--version'; Expected=$script:ExpectedVersion }
            [pscustomobject]@{ Name='self_check'; Arg='--self-check'; Expected='PASS hidden window: hit, switches, 3 rendered modes, reflection, background, leave' }
            [pscustomobject]@{ Name='display_check'; Arg='--display-check'; Expected='PASS hidden window: 120/192 DPI, suspend notification, coalesced display+resume, restored DXGI draw' }
            [pscustomobject]@{ Name='weather_check'; Arg='--weather-check'; Expected='PASS weather offline and hidden-window checks' }
            [pscustomobject]@{ Name='clock_check'; Arg='--clock-check'; Expected='PASS clock rules, native controls and in-window expiry' }
        )
        for ($specIndex = 0; $specIndex -lt $specs.Count; $specIndex++) {
            $spec = $specs[$specIndex]
            $result = Invoke-FieldCheckProcess -FilePath $stagedExe -ArgumentList @($spec.Arg) -ExpectedOutput $spec.Expected -TimeoutSeconds $TimeoutSeconds -EnvironmentOverrides $envMap
            $passed = (!$result.StartError -and !$result.TimedOut -and $result.Stopped -and $result.ExitCode -eq 0 -and $result.OutputMatched)
            $entry = [ordered]@{
                name = $spec.Name
                argument = $spec.Arg
                status = if ($passed) { 'PASS' } else { 'FAIL' }
                exit_code = $result.ExitCode
                timed_out = [bool]$result.TimedOut
                output_matched = [bool]$result.OutputMatched
                duration_ms = $result.DurationMs
            }
            [void]$checks.Add([pscustomobject]$entry)
            if (!$result.Stopped) {
                for ($remainingIndex = $specIndex + 1; $remainingIndex -lt $specs.Count; $remainingIndex++) {
                    $remaining = $specs[$remainingIndex]
                    [void]$checks.Add([pscustomobject][ordered]@{ name=$remaining.Name; argument=$remaining.Arg; status='SKIP'; exit_code=$null; timed_out=$false; output_matched=$false; duration_ms=0 })
                }
                break
            }
        }
        $report.preflight.status = 'PASS'
        $report.preflight.reason = 'sealed_version_sha256_and_isolated_staging_verified'
        $report.checks = @($checks.ToArray())
        $report.status = if (@($checks | Where-Object { $_.status -eq 'FAIL' }).Count -eq 0 -and $checks.Count -eq 5) { 'PASS' } else { 'FAIL' }
    } catch {
        if ($report.preflight.reason -eq 'not_started') { $report.preflight.reason = 'preflight_failed' }
        $report.checks = @($checks.ToArray())
        if ($outputPath -and $reportPathSafe) {
            $report.status = 'FAIL'
            if (![IO.File]::Exists($outputPath) -and ![IO.Directory]::Exists($outputPath)) {
                try { Write-FieldReport -Path $outputPath -Report ([pscustomobject]$report) } catch { [Console]::Error.WriteLine('Could not create the requested JSON report.') }
            }
        }
        [Console]::Error.WriteLine('Portable field check failed. Review the JSON preflight/check status.')
        return [pscustomobject]$report
    } finally {
        if ($sandboxCreated -and $sandbox -and $sandboxRoot) {
            try {
                $rootNow = Get-Item -LiteralPath $sandboxRoot -Force -ErrorAction Stop
                $childNow = Get-Item -LiteralPath $sandbox -Force -ErrorAction Stop
                $childPath = [IO.Path]::GetFullPath($childNow.FullName)
                $childParent = [IO.Path]::GetDirectoryName($childPath).TrimEnd([IO.Path]::DirectorySeparatorChar, [IO.Path]::AltDirectorySeparatorChar)
                $nameOk = $childNow.Name -cmatch '^HarborDesk-FieldCheck-[0-9a-f]{32}$'
                $basicPathSafe = $rootNow.PSIsContainer -and !($rootNow.Attributes -band [IO.FileAttributes]::ReparsePoint) -and
                    $childNow.PSIsContainer -and !($childNow.Attributes -band [IO.FileAttributes]::ReparsePoint) -and
                    $nameOk -and $childParent -ceq $sandboxRoot
                if ($basicPathSafe) {
                    $hasReparseBelow = @(Get-ChildItem -LiteralPath $sandbox -Force -Recurse -ErrorAction Stop | Where-Object { $_.Attributes -band [IO.FileAttributes]::ReparsePoint }).Count -gt 0
                    if (!$hasReparseBelow) { [IO.Directory]::Delete($sandbox, $true) }
                }
            } catch { }
        }
    }

    Write-FieldReport -Path $outputPath -Report ([pscustomobject]$report)
    [pscustomobject]$report
}

if ($MyInvocation.InvocationName -ne '.') {
    if (!$PortableDirectory -or !$OutputJson) {
        [Console]::Error.WriteLine('Usage: powershell.exe -NoProfile -File portable-field-check.ps1 <extracted-.8-directory> <new-output.json> [-TimeoutSeconds 60]')
        exit 2
    }
    try {
        $result = Invoke-PortableFieldCheck -PortableDirectory $PortableDirectory -OutputJson $OutputJson -TimeoutSeconds $TimeoutSeconds -DevelopmentBaseline:$DevelopmentBaseline
    } catch {
        [Console]::Error.WriteLine('Portable field check failed before a JSON result could be written.')
        exit 1
    }
    if ($result.status -ne 'PASS') { exit 1 }
    exit 0
}
