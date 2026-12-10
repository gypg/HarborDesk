#requires -Version 5.1
$ErrorActionPreference = 'Stop'
$checkPath = Join-Path $PSScriptRoot 'portable-field-check.ps1'
. $checkPath

$testTempRoot = [IO.Path]::GetFullPath([IO.Path]::GetTempPath())
Assert-NoFieldReparseAncestors -Path $testTempRoot
$testTempItem = Get-Item -LiteralPath $testTempRoot -Force -ErrorAction Stop
if (!$testTempItem.PSIsContainer -or ($testTempItem.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw 'Test temporary root must be a regular directory.' }
$testTempRoot = [IO.Path]::GetFullPath($testTempItem.FullName).TrimEnd([IO.Path]::DirectorySeparatorChar, [IO.Path]::AltDirectorySeparatorChar)
$testRoot = Join-Path $testTempRoot ('HarborDesk-FieldCheck-Test-' + [guid]::NewGuid().ToString('N'))
if ([IO.Directory]::Exists($testRoot) -or [IO.File]::Exists($testRoot)) { throw 'Test temporary directory name collision.' }
[void][IO.Directory]::CreateDirectory($testRoot)
$testRootCreated = $true
$createdTestRoot = Get-Item -LiteralPath $testRoot -Force -ErrorAction Stop
if (!$createdTestRoot.PSIsContainer -or ($createdTestRoot.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $createdTestRoot.Name -cnotmatch '^HarborDesk-FieldCheck-Test-[0-9a-f]{32}$' -or
    [IO.Path]::GetDirectoryName([IO.Path]::GetFullPath($createdTestRoot.FullName)).TrimEnd([IO.Path]::DirectorySeparatorChar, [IO.Path]::AltDirectorySeparatorChar) -cne $testTempRoot) {
    throw 'Test temporary directory failed path and reparse-point checks.'
}
$oldHash = $script:ExpectedSha256
$oldVersion = $script:ExpectedVersion
$realRunner = (Get-Command Invoke-FieldCheckProcess -CommandType Function).ScriptBlock
$realHostInfo = (Get-Command Get-FieldHostInfo -CommandType Function).ScriptBlock

function Assert-True([bool]$Condition, [string]$Message) {
    if (!$Condition) { throw $Message }
}
function Get-TestHash([string]$Path) {
    (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}
function New-Fixture([string]$Name, [string]$Version, [string]$BinaryHash, [byte[]]$Bytes) {
    $root = Join-Path $testRoot $Name
    [void][IO.Directory]::CreateDirectory((Join-Path $root 'docs'))
    [IO.File]::WriteAllBytes((Join-Path $root 'HarborDock.exe'), $Bytes)
    $proof = [ordered]@{ version=$Version; binary_sha256=$BinaryHash } | ConvertTo-Json -Compress
    [IO.File]::WriteAllText((Join-Path $root 'docs\verification.json'), $proof, (New-Object Text.UTF8Encoding($false)))
    $root
}
try {
    if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) { throw 'These tests require Windows PowerShell.' }

    # Exercise the real process runner with spaces, CJK text, exact-output checks, exit codes and timeout cleanup.
    $runnerScript = Join-Path $testRoot 'runner fixture 路径 空格.ps1'
    $recordPath = Join-Path $testRoot '记录 中文 路径.txt'
    [IO.File]::WriteAllText($runnerScript, 'param([string]$Message, [string]$RecordPath, [int]$SleepSeconds, [int]$Exit, [int]$ExtraLine); if ($SleepSeconds -gt 0) { Start-Sleep -Seconds $SleepSeconds }; [IO.File]::WriteAllText($RecordPath, $Message, (New-Object Text.UnicodeEncoding($false, $true))); [Console]::WriteLine("OK"); if ($ExtraLine) { [Console]::WriteLine() }; exit $Exit', (New-Object Text.UTF8Encoding($false)))
    $psExe = Join-Path $PSHOME 'powershell.exe'
    $runnerEnv = @{
        SystemRoot=$env:SystemRoot; WINDIR=$env:SystemRoot; SystemDrive=[IO.Path]::GetPathRoot($env:SystemRoot).TrimEnd('\')
        PATH=(Join-Path $env:SystemRoot 'System32') + ';' + $env:SystemRoot; COMSPEC=(Join-Path $env:SystemRoot 'System32\cmd.exe')
        OS='Windows_NT'; USERPROFILE=$testRoot; HOME=$testRoot; APPDATA=$testRoot; LOCALAPPDATA=$testRoot; TEMP=$testRoot; TMP=$testRoot
        PSModulePath=$env:PSModulePath
    }
    $wideText = '中文 参数 有空格'
    $actual = Invoke-FieldCheckProcess -FilePath $psExe -ArgumentList @('-NoLogo','-NoProfile','-NonInteractive','-File',$runnerScript,$wideText,$recordPath,'0','0','0') -ExpectedOutput 'OK' -TimeoutSeconds 10 -EnvironmentOverrides $runnerEnv
    $recordedText = [IO.File]::ReadAllText($recordPath,(New-Object Text.UnicodeEncoding($false, $true)))
    Assert-True ($actual.ExitCode -eq 0 -and $actual.OutputMatched -and !$actual.TimedOut -and $recordedText -ceq $wideText) 'Process runner failed CJK/space argument or path round-trip.'
    $mismatch = Invoke-FieldCheckProcess -FilePath $psExe -ArgumentList @('-NoLogo','-NoProfile','-NonInteractive','-File',$runnerScript,'actual',$recordPath,'0','0','0') -ExpectedOutput 'expected' -TimeoutSeconds 10 -EnvironmentOverrides $runnerEnv
    Assert-True ($mismatch.ExitCode -eq 0 -and !$mismatch.OutputMatched) 'Output mismatch was not detected.'
    $multiline = Invoke-FieldCheckProcess -FilePath $psExe -ArgumentList @('-NoLogo','-NoProfile','-NonInteractive','-File',$runnerScript,'ok',$recordPath,'0','0','1') -ExpectedOutput 'OK' -TimeoutSeconds 10 -EnvironmentOverrides $runnerEnv
    Assert-True ($multiline.ExitCode -eq 0 -and !$multiline.OutputMatched) 'Unexpected extra output line was accepted.'
    $nonzero = Invoke-FieldCheckProcess -FilePath $psExe -ArgumentList @('-NoLogo','-NoProfile','-NonInteractive','-File',$runnerScript,'ok',$recordPath,'0','7','0') -ExpectedOutput 'OK' -TimeoutSeconds 10 -EnvironmentOverrides $runnerEnv
    Assert-True ($nonzero.ExitCode -eq 7 -and $nonzero.OutputMatched) 'Nonzero exit code was not preserved for caller validation.'
    $timeout = Invoke-FieldCheckProcess -FilePath $psExe -ArgumentList @('-NoLogo','-NoProfile','-NonInteractive','-File',$runnerScript,'late',$recordPath,'5','0','0') -ExpectedOutput 'OK' -TimeoutSeconds 1 -EnvironmentOverrides $runnerEnv
    Assert-True ($timeout.TimedOut -and $timeout.Stopped) 'Timed process did not time out and stop.'
    Write-Output 'PASS process runner: quoting, exact output, exit code, bounded timeout'

    $bytes = [Text.Encoding]::ASCII.GetBytes('sealed-fixture-for-mocked-orchestration')
    $hash = Get-TestHash (Join-Path $testRoot 'runner fixture 路径 空格.ps1')
    $script:ExpectedSha256 = $hash
    $script:ExpectedVersion = 'HarborDesk Dock 0.6.0-preview.8'
    $good = New-Fixture 'positive package' $script:ExpectedVersion $hash $bytes
    # Replace the fixture hash with the actual fixture bytes' digest.
    $hash = Get-TestHash (Join-Path $good 'HarborDock.exe')
    $script:ExpectedSha256 = $hash
    $proofPath = Join-Path $good 'docs\verification.json'
    [IO.File]::WriteAllText($proofPath, (@{version=$script:ExpectedVersion;binary_sha256=$hash} | ConvertTo-Json -Compress), (New-Object Text.UTF8Encoding($false)))

    Set-Item -LiteralPath Function:\Get-FieldHostInfo -Value {
        [pscustomobject][ordered]@{os_family='Windows';build=19045;architecture='x64';product_type='workstation';elevated=$false}
    }

    $script:FieldProcessCalls = 0
    $script:FieldSimulatedResults = @{
        '--version'=@{ output=$script:ExpectedVersion; exit=0 }
        '--self-check'=@{ output='PASS hidden window: hit, switches, 3 rendered modes, reflection, background, leave'; exit=0 }
        '--display-check'=@{ output='PASS hidden window: 120/192 DPI, suspend notification, coalesced display+resume, restored DXGI draw'; exit=0 }
        '--weather-check'=@{ output='PASS weather offline and hidden-window checks'; exit=0 }
        '--clock-check'=@{ output='PASS clock rules, native controls and in-window expiry'; exit=0 }
    }
    Set-Item -LiteralPath Function:\Invoke-FieldCheckProcess -Value {
        param($FilePath,$ArgumentList,$ExpectedOutput,$TimeoutSeconds,$EnvironmentOverrides)
        $script:FieldProcessCalls++
        $fixture = $script:FieldSimulatedResults[[string]$ArgumentList[0]]
        [pscustomobject]@{ExitCode=$fixture.exit;TimedOut=$false;Stopped=$true;OutputMatched=($fixture.output -ceq $ExpectedOutput);DurationMs=1;StartError=$false}
    }
    $positiveOut = Join-Path $testRoot 'positive result.json'
    $positive = Invoke-PortableFieldCheck -PortableDirectory $good -OutputJson $positiveOut -TimeoutSeconds 5 -DevelopmentBaseline
    $checkSummary = @($positive.checks | ForEach-Object { '{0}:{1}:{2}:{3}' -f $_.name,$_.status,$_.output_matched,$_.exit_code }) -join ','
    Assert-True ($positive.status -eq 'PASS' -and $positive.checks.Count -eq 5 -and $script:FieldProcessCalls -eq 5) ("Positive orchestration failed: status={0}; reason={1}; checks={2}; calls={3}; items={4}" -f $positive.status,$positive.preflight.reason,$positive.checks.Count,$script:FieldProcessCalls,$checkSummary)
    Assert-True ($positive.host.build -eq 19045 -and $positive.host.architecture -eq 'x64' -and !$positive.host.elevated -and !$positive.field_eligible -and $positive.development_baseline) 'Development report did not retain the Win10 build/x64 state and field_eligible=false.'
    Assert-True ($positive.field_observations.mixed_dpi_physical_displays -eq 'NOT_TESTED' -and $positive.field_observations.real_system_sleep_wake -eq 'NOT_TESTED') 'Physical field observations were incorrectly marked as tested.'
    $written = Get-Content -LiteralPath $positiveOut -Raw | ConvertFrom-Json
    Assert-True ($written.status -eq 'PASS' -and $written.host.build -eq $positive.host.build) 'JSON report did not preserve the observed outcome and host build.'
    Write-Output 'PASS orchestration contract: Win10 development target, field_eligible=false, five result cases, JSON'

    $defaultWin10Out = Join-Path $testRoot 'default win10 report.json'
    $defaultWin10 = Invoke-PortableFieldCheck -PortableDirectory $good -OutputJson $defaultWin10Out -TimeoutSeconds 5 2>$null
    Assert-True ($defaultWin10.status -eq 'FAIL' -and !$defaultWin10.field_eligible -and !$defaultWin10.development_baseline -and $defaultWin10.host.build -eq 19045) 'Default Win10 execution was not reported as non-field-eligible.'

    # Each negative preflight must fail closed and invoke no child process.
    $script:FieldProcessCalls = 0
    $renamed = Join-Path $testRoot 'renamed package'
    [void][IO.Directory]::CreateDirectory((Join-Path $renamed 'docs'))
    Copy-Item -LiteralPath (Join-Path $good 'HarborDock.exe') -Destination (Join-Path $renamed 'HarborDock-renamed.exe')
    Copy-Item -LiteralPath (Join-Path $good 'docs\verification.json') -Destination (Join-Path $renamed 'docs\verification.json')
    $renameOut = Join-Path $testRoot 'rename result.json'
    $renameResult = Invoke-PortableFieldCheck -PortableDirectory $renamed -OutputJson $renameOut -TimeoutSeconds 5 -DevelopmentBaseline 2>$null
    Assert-True ($renameResult.status -eq 'FAIL' -and $script:FieldProcessCalls -eq 0 -and (Test-Path -LiteralPath $renameOut)) 'Renamed EXE was not rejected before execution.'

    $badVersion = New-Fixture 'wrong version' 'HarborDesk Dock 0.6.0-preview.7' $hash $bytes
    $versionOut = Join-Path $testRoot 'version result.json'
    $versionResult = Invoke-PortableFieldCheck -PortableDirectory $badVersion -OutputJson $versionOut -TimeoutSeconds 5 -DevelopmentBaseline 2>$null
    Assert-True ($versionResult.status -eq 'FAIL' -and $versionResult.preflight.version_matched -eq $false -and $script:FieldProcessCalls -eq 0) 'Wrong package version was accepted.'

    $badHash = New-Fixture 'wrong hash' $script:ExpectedVersion ('0' * 64) $bytes
    $hashOut = Join-Path $testRoot 'hash result.json'
    $hashResult = Invoke-PortableFieldCheck -PortableDirectory $badHash -OutputJson $hashOut -TimeoutSeconds 5 -DevelopmentBaseline 2>$null
    Assert-True ($hashResult.status -eq 'FAIL' -and $hashResult.preflight.sha256_matched -eq $false -and $script:FieldProcessCalls -eq 0) 'Wrong EXE hash was accepted.'

    $existingOut = Join-Path $testRoot 'existing result.json'
    [IO.File]::WriteAllText($existingOut, '{}')
    $existingResult = Invoke-PortableFieldCheck -PortableDirectory $good -OutputJson $existingOut -TimeoutSeconds 5 -DevelopmentBaseline 2>$null
    Assert-True ($existingResult.status -eq 'FAIL' -and (Get-Content -LiteralPath $existingOut -Raw) -eq '{}') 'Existing output JSON was overwritten.'
    Assert-True ($script:FieldProcessCalls -eq 0) 'A negative preflight started a child process.'
    Write-Output 'PASS negative cases: renamed EXE, wrong version, wrong hash, existing output; no target execution'

    $insideOut = Join-Path $good 'must-not-be-created.json'
    $insideResult = Invoke-PortableFieldCheck -PortableDirectory $good -OutputJson $insideOut -TimeoutSeconds 5 -DevelopmentBaseline 2>$null
    Assert-True ($insideResult.status -eq 'FAIL' -and !(Test-Path -LiteralPath $insideOut)) 'Failure handling wrote a report into the input package.'

    # Exercise the actual command-line exit contract in a fresh Windows PowerShell process.
    function Invoke-CheckerCli([string]$InputDirectory, [string]$OutputPath) {
        $arguments = @('-NoLogo','-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass','-File',$checkPath,$InputDirectory,$OutputPath,'-TimeoutSeconds','5','-DevelopmentBaseline')
        Invoke-FieldCheckProcess -FilePath $psExe -ArgumentList $arguments -ExpectedOutput '' -TimeoutSeconds 15 -EnvironmentOverrides $runnerEnv
    }
    Set-Item -LiteralPath Function:\Invoke-FieldCheckProcess -Value $realRunner
    $cliVersionOut = Join-Path $testRoot 'cli version fail.json'
    $cliVersionResult = Invoke-CheckerCli $badVersion $cliVersionOut
    Assert-True ($cliVersionResult.ExitCode -eq 1 -and (Test-Path -LiteralPath $cliVersionOut)) ("Wrong-version CLI invocation contract failed: exit={0}; start_error={1}; timeout={2}; report={3}" -f $cliVersionResult.ExitCode,$cliVersionResult.StartError,$cliVersionResult.TimedOut,(Test-Path -LiteralPath $cliVersionOut))
    $cliHashOut = Join-Path $testRoot 'cli hash fail.json'
    $cliHashResult = Invoke-CheckerCli $badHash $cliHashOut
    Assert-True ($cliHashResult.ExitCode -eq 1 -and (Test-Path -LiteralPath $cliHashOut)) 'Tampered-EXE CLI invocation did not exit nonzero with its report.'
    $cliExisting = Join-Path $testRoot 'cli existing.json'
    [IO.File]::WriteAllText($cliExisting, '{}')
    $cliExistingResult = Invoke-CheckerCli $good $cliExisting
    Assert-True ($cliExistingResult.ExitCode -eq 1 -and (Get-Content -LiteralPath $cliExisting -Raw) -eq '{}') 'Existing-output CLI invocation did not fail without overwriting the file.'
    Write-Output 'PASS CLI failure exit codes: old version, tampered EXE, existing output'
    Set-Item -LiteralPath Function:\Invoke-FieldCheckProcess -Value {
        param($FilePath,$ArgumentList,$ExpectedOutput,$TimeoutSeconds,$EnvironmentOverrides)
        $script:FieldProcessCalls++
        $fixture = $script:FieldSimulatedResults[[string]$ArgumentList[0]]
        [pscustomobject]@{ExitCode=$fixture.exit;TimedOut=$false;Stopped=$true;OutputMatched=($fixture.output -ceq $ExpectedOutput);DurationMs=1;StartError=$false}
    }

    # A command that returns zero but prints the wrong text is a failed item in the resulting report.
    $script:FieldSimulatedResults['--self-check'] = @{output='unexpected output';exit=0}
    $mismatchOut = Join-Path $testRoot 'mismatch result.json'
    $mismatchResult = Invoke-PortableFieldCheck -PortableDirectory $good -OutputJson $mismatchOut -TimeoutSeconds 5 -DevelopmentBaseline
    Assert-True ($mismatchResult.status -eq 'FAIL' -and $mismatchResult.checks[1].status -eq 'FAIL' -and $mismatchResult.checks[1].output_matched -eq $false) 'Orchestration accepted a mismatched self-check output.'
    Write-Output 'PASS mismatch: incorrect command output makes overall JSON FAIL'
    Write-Output 'PASS all portable field-check tests'
} finally {
    Set-Item -LiteralPath Function:\Invoke-FieldCheckProcess -Value $realRunner
    Set-Item -LiteralPath Function:\Get-FieldHostInfo -Value $realHostInfo
    $script:ExpectedSha256 = $oldHash
    $script:ExpectedVersion = $oldVersion
    if ($testRootCreated -and [IO.Directory]::Exists($testRoot)) {
        try {
            $rootNow = Get-Item -LiteralPath $testTempRoot -Force -ErrorAction Stop
            $childNow = Get-Item -LiteralPath $testRoot -Force -ErrorAction Stop
            $childParent = [IO.Path]::GetDirectoryName([IO.Path]::GetFullPath($childNow.FullName)).TrimEnd([IO.Path]::DirectorySeparatorChar, [IO.Path]::AltDirectorySeparatorChar)
            $hasReparseBelow = @(Get-ChildItem -LiteralPath $testRoot -Force -Recurse -ErrorAction Stop | Where-Object { $_.Attributes -band [IO.FileAttributes]::ReparsePoint }).Count -gt 0
            if ($rootNow.PSIsContainer -and !($rootNow.Attributes -band [IO.FileAttributes]::ReparsePoint) -and
                $childNow.PSIsContainer -and !($childNow.Attributes -band [IO.FileAttributes]::ReparsePoint) -and
                $childNow.Name -cmatch '^HarborDesk-FieldCheck-Test-[0-9a-f]{32}$' -and $childParent -ceq $testTempRoot -and !$hasReparseBelow) {
                [IO.Directory]::Delete($testRoot, $true)
            }
        } catch { }
    }
}
