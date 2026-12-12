#requires -Version 5.1
[CmdletBinding()]
param(
    [string]$TrialDirectory = $PSScriptRoot,
    [ValidateSet('44', '45')][string]$Version = '45',
    [switch]$VersionOnly,
    [switch]$Windowed,
    [switch]$Legacy,
    [switch]$Desktop,
    [switch]$ModelCheck,
    [switch]$RestartCheck
)

$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$root = (Get-Item -LiteralPath $TrialDirectory -Force).FullName
$exe = Join-Path $root "$Version/HarborDock.exe"
$expectedHash = @{'44'='@OLD_EXE_SHA@'; '45'='@NEW_EXE_SHA@'}[$Version]
$expectedVersion = @{'44'='@BASE_VERSION@'; '45'='@VERSION_TEXT@'}[$Version]
$modes = @($VersionOnly.IsPresent, $Windowed.IsPresent, $Legacy.IsPresent, $Desktop.IsPresent,
           $ModelCheck.IsPresent, $RestartCheck.IsPresent)
if (@($modes | Where-Object { $_ }).Count -ne 1) { throw 'exactly_one_trial_mode_required' }

$dirs = @{
    LOCALAPPDATA = 'local'; APPDATA = 'roaming'; PROGRAMDATA = 'common'
    TEMP = 'temp'; TMP = 'temp'; USERPROFILE = 'home'; HOME = 'home'
}
foreach ($name in @('local', 'roaming', 'common', 'temp', 'home', 'legacy177',
                    'desktop-state', 'desktop-user', 'desktop-public')) {
    $path = Join-Path $root "profile/$name"
    [IO.Directory]::CreateDirectory($path) | Out-Null
}

foreach ($path in @($exe) + @($dirs.Values | ForEach-Object { Join-Path $root "profile/$_" })) {
    for ($item = $path; $item; $item = [IO.Path]::GetDirectoryName($item)) {
        if ([IO.File]::Exists($item) -or [IO.Directory]::Exists($item)) {
            if ([IO.File]::GetAttributes($item) -band [IO.FileAttributes]::ReparsePoint) {
                throw 'unexpected_link_in_trial'
            }
        }
        if ([IO.Path]::GetFullPath($item) -eq [IO.Path]::GetPathRoot($item).TrimEnd('\')) { break }
    }
}

$info = [Diagnostics.ProcessStartInfo]::new()
$info.FileName = $exe
$info.WorkingDirectory = Join-Path $root 'profile/temp'
$info.UseShellExecute = $false
foreach ($key in $dirs.Keys) {
    $info.EnvironmentVariables[$key] = Join-Path $root ('profile/' + $dirs[$key])
}
$trialHome = $info.EnvironmentVariables['USERPROFILE']
$info.EnvironmentVariables['HOMEDRIVE'] = [IO.Path]::GetPathRoot($trialHome).TrimEnd('\')
$info.EnvironmentVariables['HOMEPATH'] = $trialHome.Substring(2)
foreach ($key in @($info.EnvironmentVariables.Keys)) {
    if ($key -match '^(HARBORDOCK_|HARBORDESK_|HARBOR_)') { $info.EnvironmentVariables.Remove($key) }
}

$file = [IO.File]::Open($exe, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
try {
    $digest = [Security.Cryptography.SHA256]::Create()
    try { $actualHash = [BitConverter]::ToString($digest.ComputeHash($file)).Replace('-', '') }
    finally { $digest.Dispose() }
    if ($actualHash -ine $expectedHash) { throw 'unexpected_trial_executable' }
    if (($Desktop -or $RestartCheck) -and $Version -ne '45') { throw 'desktop_collections_require_45' }

    if ($RestartCheck) {
        $restart = Join-Path $root ('profile/temp/restart-' + [guid]::NewGuid().ToString('N'))
        foreach ($mode in @('write', 'read')) {
            $info.Arguments = '--desktop-collections-restart-' + $mode + ' "' + $restart + '"'
            $info.CreateNoWindow = $true
            $info.RedirectStandardOutput = $true
            $info.RedirectStandardError = $true
            $info.StandardOutputEncoding = [Text.UTF8Encoding]::new($false)
            $info.StandardErrorEncoding = [Text.UTF8Encoding]::new($false)
            $child = [Diagnostics.Process]::Start($info)
            try {
                $outTask = $child.StandardOutput.ReadToEndAsync()
                $errTask = $child.StandardError.ReadToEndAsync()
                if (-not $child.WaitForExit(30000)) { throw 'restart_check_timeout' }
                $observed = $outTask.GetAwaiter().GetResult()
                $errors = $errTask.GetAwaiter().GetResult()
                if ($child.ExitCode -ne 0 -or $errors) { throw ('restart_check_failed: ' + $errors) }
                $proof = ConvertFrom-Json -InputObject $observed
                if ($proof.status -cne 'passed' -or $proof.mode -cne ('restart-' + $mode)) {
                    throw 'restart_check_output_mismatch'
                }
                if ($mode -ceq 'read' -and (!$proof.state_restored -or !$proof.native_hosts_restored -or !$proof.bytes_preserved)) {
                    throw 'restart_check_readback_mismatch'
                }
            } finally { $child.Dispose() }
        }
        Write-Output 'PASS preview45 separate-process restart and preserved bytes'
        return
    }

    if ($VersionOnly -or $ModelCheck) {
        $info.Arguments = if ($ModelCheck) {'--icon-collections-model-check'} else {'--version'}
        $info.CreateNoWindow = $true
        $info.RedirectStandardOutput = $true
        $info.RedirectStandardError = $true
        $info.StandardOutputEncoding = [Text.UTF8Encoding]::new($false)
        $info.StandardErrorEncoding = [Text.UTF8Encoding]::new($false)
    } elseif ($Windowed) {
        $info.Arguments = '--windowed'
    } elseif ($Legacy) {
        $directory = Join-Path $root 'profile/legacy177'
        $info.Arguments = '--icon-collections "' + $directory + '"'
    } elseif ($Desktop) {
        $state = Join-Path $root 'profile/desktop-state'
        $user = Join-Path $root 'profile/desktop-user'
        $public = Join-Path $root 'profile/desktop-public'
        $collections = @(
            @{ id='default'; title='图标收纳'; bounds=$null; mode='expanded'; layout='icons'; role='applications'; parent=$null; active_tab=$null; items=@(); dismissed=@(); appearance=@{enabled=$true;locked=$false;material='liquid';icon_scale=70;icon_spacing=8;show_names=$true;accent=0} },
            @{ id='files'; title='文件'; bounds=$null; mode='expanded'; layout='icons'; role='files'; parent='default'; active_tab=$null; items=@(); dismissed=@(); appearance=@{enabled=$true;locked=$false;material='liquid';icon_scale=70;icon_spacing=8;show_names=$true;accent=0} },
            @{ id='second45'; title='独立窗口 45'; bounds=@{x=520;y=180;width=320;height=560}; mode='expanded'; layout='list'; role='none'; parent=$null; active_tab=$null; items=@(); dismissed=@(); appearance=@{enabled=$true;locked=$false;material='liquid';icon_scale=70;icon_spacing=8;show_names=$true;accent=0} }
        )
        $identity = @($state, $user, $public) | ForEach-Object { ([IO.Path]::GetFullPath($_)).Replace('/', '\').ToLowerInvariant() }
        $identity = ($identity -join '|')
        $document = @{
            version = 2; root = $identity
            state = @{
                collections = $collections; selected_host = 'default'; dismissed = @(); next_id = 1
                applications_retired = $false; files_retired = $false
                new_entries = @{ enabled=$true; seeded=$false; collection=$null; known=@() }
            }
        } | ConvertTo-Json -Depth 20
        $stateFile = Join-Path $state '.HarborDock39/collections.json'
        [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($stateFile)) | Out-Null
        if (-not [IO.File]::Exists($stateFile)) {
            [IO.File]::WriteAllText($stateFile, $document + "`n", [Text.UTF8Encoding]::new($false))
        }
        $quote = { param([string]$value) '"' + $value.Replace('"', '\"') + '"' }
        $info.Arguments = '--desktop-collections ' + (& $quote $state) + ' ' + (& $quote $user) + ' ' + (& $quote $public)
    }

    $process = [Diagnostics.Process]::Start($info)
    try {
        if ($VersionOnly -or $ModelCheck) {
            $stdoutTask = $process.StandardOutput.ReadToEndAsync()
            $stderrTask = $process.StandardError.ReadToEndAsync()
            if (-not $process.WaitForExit(30000)) { throw 'version_check_timeout' }
            $stdout = $stdoutTask.GetAwaiter().GetResult().Replace("`r`n", "`n").Trim()
            $stderr = $stderrTask.GetAwaiter().GetResult().Trim()
            $expectedOutput = if ($ModelCheck) {'图标收纳纯模型契约通过：19 项'} else {$expectedVersion}
            if ($process.ExitCode -ne 0 -or $stderr -or $stdout -cne $expectedOutput) {
                throw 'trial_version_check_failed'
            }
            Write-Output $stdout
        } else {
            $process.WaitForExit()
        }
        if ($process.ExitCode -ne 0) { throw 'trial_process_failed' }
    } finally {
        $process.Dispose()
    }
} finally {
    $file.Dispose()
}
