$ErrorActionPreference = 'Stop'
$target = $env:HD_UPDATE_TARGET
$source = $env:HD_UPDATE_SOURCE
$oldHash = $env:HD_UPDATE_OLD
$newHash = $env:HD_UPDATE_NEW
$restartDock = $env:HD_UPDATE_DOCK -eq '1'
$ownerId = [int]$env:HD_UPDATE_PID
$managed = $env:HD_UPDATE_MANAGED -eq '1'
$archive = $env:HD_UPDATE_ARCHIVE
$archiveHash = $env:HD_UPDATE_ARCHIVE_HASH
$previousVersion = $env:HD_UPDATE_CURRENT
$nextVersion = $env:HD_UPDATE_VERSION
$toolHash = $env:HD_UPDATE_TOOL_HASH
$verifierHash = $env:HD_UPDATE_VERIFIER_HASH
$original = $target
$ticket = [Guid]::NewGuid().ToString('N')
$backup = $target + '.' + $ticket + '.bak'
$pending = $target + '.' + $ticket + '.tmp'
$receipt = $source + '.install.txt'
$swapped = $false
$copied = $false
$ready = $null
foreach ($key in 'TARGET','SOURCE','OLD','NEW','DOCK','PID','MANAGED','ARCHIVE','ARCHIVE_HASH','CURRENT','VERSION','TOOL_HASH','VERIFIER_HASH') {
    [Environment]::SetEnvironmentVariable(('HD_UPDATE_' + $key), $null, 'Process')
}

function Confirm-Image([string]$Path, [string]$Expected) {
    if ([IO.File]::GetAttributes($Path) -band [IO.FileAttributes]::ReparsePoint) { throw 'Redirected program file' }
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
        $stream = [IO.File]::OpenRead($Path)
        try { $actual = [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-', '') }
        finally { $stream.Dispose() }
    } finally { $sha.Dispose() }
    if ($actual -ne $Expected) { throw 'Program changed during update' }
}

function Start-HarborDock {
    $launchArgs = if ($restartDock) { '--edge-dock' } else { '--studio','settings' }
    Start-Process -FilePath $target -ArgumentList $launchArgs -WindowStyle Hidden -PassThru
}

function Clear-InstalledPayload {
    if ($nextVersion -notmatch '^\d+\.\d+\.\d+(-preview\.\d+)?$') { return }
    $local = if ($env:HARBORDOCK_COEXIST_ROOT) { $env:HARBORDOCK_COEXIST_ROOT } else { $env:LOCALAPPDATA }
    $stage = Join-Path (Join-Path $local 'HarborDesk\updates') $nextVersion
    if ([IO.Path]::GetDirectoryName($source) -ne $stage -or $target -eq $source -or $target -eq $archive) { return }
    for ($dir = [IO.DirectoryInfo]::new($stage); $dir; $dir = $dir.Parent) {
        if (!$dir.Exists -or ($dir.Attributes -band [IO.FileAttributes]::ReparsePoint)) { return }
    }
    if ([IO.Path]::GetFileName($source) -cnotin 'HarborDock.unpacked.exe','HarborDock.exe') { return }
    Confirm-Image $target $newHash
    Confirm-Image $source $newHash
    if ($archive) {
        $allowed = @("HarborDock-$nextVersion-windows-x64-public.zip","HarborDock-$previousVersion-to-$nextVersion-windows-x64.hdelta")
        if ([IO.Path]::GetDirectoryName($archive) -ne $stage -or [IO.Path]::GetFileName($archive) -cnotin $allowed) { return }
        Confirm-Image $archive $archiveHash
        Remove-Item -LiteralPath $archive
    }
    Remove-Item -LiteralPath $source
}

function Switch-Managed([string]$Action, [string]$From, [string]$To) {
    $tool = Join-Path $folder 'tools\user-install\HarborDock-UserInstall.ps1'
    Confirm-Image $tool $toolHash
    Confirm-Image (Join-Path $folder 'tools\verify-portable.ps1') $verifierHash
    $options = @('-ExpectedActiveVersion',$From,'-ExpectedNextVersion',$To)
    if ($Action -eq 'Upgrade') { $options += @('-ZipPath',$archive,'-ExpectedSHA256',$archiveHash) }
    $report = & (Join-Path $PSHOME 'powershell.exe') -NoProfile -NonInteractive -WindowStyle Hidden -File $tool $Action @options
    if ($LASTEXITCODE -ne 0 -or ($report | ConvertFrom-Json).ActiveVersion -cne $To) {
        throw 'Could not switch the active installation'
    }
}

try {
    $owner = Get-Process -Id $ownerId -ErrorAction SilentlyContinue
    if ($owner) {
        $ownerPath = $owner.Path
        if (!$owner.HasExited -and ($ownerPath -ne $target -or !$owner.WaitForExit(30000))) {
            throw 'Update owner mismatch or still running'
        }
    }
    Confirm-Image $source $newHash
    if ($managed) {
        $folder = [IO.Path]::GetDirectoryName($original)
        $versions = Join-Path $env:LOCALAPPDATA 'Programs\HarborDock\versions'
        $currentVersion = [IO.Path]::GetFileName($folder)
        if ([IO.Path]::GetDirectoryName($folder) -ne $versions -or [IO.Path]::GetFileName($original) -ne 'HarborDock.exe') {
            throw 'Unexpected install location'
        }
        Confirm-Image $original $oldHash
        Confirm-Image $archive $archiveHash
        Switch-Managed 'Upgrade' $currentVersion $nextVersion
        $target = Join-Path (Join-Path $versions $nextVersion) 'HarborDock.exe'
    } else {
        [IO.File]::Copy($source, $pending, $false)
        $copied = $true
        Confirm-Image $pending $newHash
        Confirm-Image $target $oldHash
        [IO.File]::Replace($pending, $target, $backup, $true)
    }
    $swapped = $true
    Confirm-Image $target $newHash
    try {
        $ready = [Threading.EventWaitHandle]::new($false, 'ManualReset', ('Local\HarborDock.Update.' + $ticket))
        $env:HD_UPDATE_READY = $ticket
    } catch { $ready = $null }
    try { $started = Start-HarborDock }
    finally { [Environment]::SetEnvironmentVariable('HD_UPDATE_READY', $null, 'Process') }
    $null = $started.WaitForExit(1200)
    $confirmed = $false
    for ($attempt = 0; $ready -and !$started.HasExited -and $attempt -lt 150; $attempt++) {
        if ($ready.WaitOne(200)) {
            $confirmed = $started.Path -eq $target -and !$started.HasExited
            break
        }
    }
    if ($started.HasExited -and $started.ExitCode -ne 0) { throw 'New program failed to start' }
    $swapped = $false
    [IO.File]::WriteAllText($receipt, ('installed ' + $ticket))
    if ($confirmed) {
        try { Clear-InstalledPayload } catch { }
    }
    if ($restartDock) {
        Start-Process -FilePath $target -ArgumentList '--studio','settings' -WindowStyle Hidden
    }
} catch {
    $reason = $_.Exception.Message
    if ($swapped) {
        try {
            if ($managed) {
                Confirm-Image $original $oldHash
                Switch-Managed 'Rollback' $nextVersion $currentVersion
                $target = $original
            } else {
                Confirm-Image $backup $oldHash
                [IO.File]::Replace($backup, $target, ($target + '.' + $ticket + '.failed'), $true)
            }
            Confirm-Image $target $oldHash
            $null = Start-HarborDock
        } catch { $reason += '; recovery: ' + $_.Exception.Message }
    }
    [IO.File]::WriteAllText($receipt, ('failed ' + $reason))
    exit 1
} finally {
    if ($ready) { $ready.Dispose() }
    if ($copied -and [IO.File]::Exists($pending)) {
        Remove-Item -LiteralPath $pending -Force
    }
}
