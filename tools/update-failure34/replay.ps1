param(
    [Parameter(Mandatory = $true)][string]$EvidenceRoot,
    [ValidateSet('final', 'entry2')][string]$Pair = 'final',
    [Parameter(Mandatory = $true)][string]$OutputName,
    [string]$Python = 'python'
)

$ErrorActionPreference = 'Stop'
$qaRoot = (Resolve-Path -LiteralPath $EvidenceRoot).ProviderPath
$previous = Join-Path $qaRoot 'entry34-33-dual-host-3\真实解压 [33-34] & WindowsPowerShell51\33\HarborDock.exe'
$previousHash = 'ee9b8b6f1b16c908047230d7da000b361a8399df70bb59dc98363dde1a2379a1'
if ($OutputName -notmatch '^update-failure34-[A-Za-z0-9_-]+$') {
    throw 'OutputName must be a new update-failure34-* directory name.'
}
if ($Pair -eq 'final') {
    $candidate = Join-Path $qaRoot 'cumulative34-product-1\HarborDock.exe'
    $candidateHash = '75dc898ff620774ffa4993368051c745145bd55c72f0c7bd61cf66581dbd73b4'
    $version = 'HarborDesk Dock 0.6.0-preview.34'
} else {
    $candidate = Join-Path $qaRoot 'entry34-33-dual-host-3\真实解压 [33-34] & WindowsPowerShell51\34\HarborDock.exe'
    $candidateHash = '0cd6ef7639d8c0c55bb3397c058462dc52774f5ec59dea5b737e33d6c7925070'
    $version = 'HarborDesk Dock 0.6.0-preview.34+taskbar-entry.2'
}
$output = Join-Path $qaRoot $OutputName
& $Python -B -X utf8 (Join-Path $PSScriptRoot 'run.py') $candidate `
    --previous $previous --exe-sha256 $candidateHash --previous-sha256 $previousHash `
    --candidate-version $version --out $output
exit $LASTEXITCODE
