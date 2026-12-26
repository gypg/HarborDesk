$ErrorActionPreference = 'Stop'
$target = $env:HD_UPDATE_TARGET
$source = $env:HD_UPDATE_SOURCE
$oldHash = $env:HD_UPDATE_OLD
$newHash = $env:HD_UPDATE_NEW
$restartDock = $env:HD_UPDATE_DOCK -eq '1'
$ownerId = [int]$env:HD_UPDATE_PID
$ticket = [Guid]::NewGuid().ToString('N')
$backup = $target + '.' + $ticket + '.bak'
$pending = $target + '.' + $ticket + '.tmp'
$receipt = $source + '.install.txt'
$swapped = $false
$copied = $false
foreach ($key in 'TARGET','SOURCE','OLD','NEW','DOCK','PID') {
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

try {
    $owner = Get-Process -Id $ownerId -ErrorAction SilentlyContinue
    if ($owner) {
        $ownerPath = $owner.Path
        if (!$owner.HasExited -and ($ownerPath -ne $target -or !$owner.WaitForExit(30000))) {
            throw 'Update owner mismatch or still running'
        }
    }
    Confirm-Image $source $newHash
    [IO.File]::Copy($source, $pending, $false)
    $copied = $true
    Confirm-Image $pending $newHash
    Confirm-Image $target $oldHash
    [IO.File]::Replace($pending, $target, $backup, $true)
    $swapped = $true
    Confirm-Image $target $newHash
    $started = Start-HarborDock
    if ($started.WaitForExit(1200) -and $started.ExitCode -ne 0) { throw 'New program failed to start' }
    $swapped = $false
    [IO.File]::WriteAllText($receipt, ('installed ' + $ticket))
    if ($restartDock) {
        Start-Process -FilePath $target -ArgumentList '--studio','settings' -WindowStyle Hidden
    }
} catch {
    $reason = $_.Exception.Message
    if ($swapped) {
        Confirm-Image $backup $oldHash
        [IO.File]::Replace($backup, $target, ($target + '.' + $ticket + '.failed'), $true)
        Confirm-Image $target $oldHash
        try { $null = Start-HarborDock } catch { $reason += '; original could not restart' }
    }
    [IO.File]::WriteAllText($receipt, ('failed ' + $reason))
    exit 1
} finally {
    if ($copied -and [IO.File]::Exists($pending)) {
        Remove-Item -LiteralPath $pending -Force
    }
}
