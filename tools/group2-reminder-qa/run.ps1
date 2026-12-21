param(
    [Parameter(Mandatory=$true)][string]$OutputDirectory,
    [Parameter(Mandatory=$true)][string]$AdapterCandidate
)
$ErrorActionPreference = 'Stop'
$rustCargo = (rustup which cargo).Trim()
if ($LASTEXITCODE -ne 0) { throw 'rustup which cargo failed' }
$rustBin = Split-Path -Parent $rustCargo
$env:RUSTC = Join-Path $rustBin 'rustc.exe'
$env:RUSTDOC = Join-Path $rustBin 'rustdoc.exe'
$env:CARGO_BUILD_JOBS = '1'
python (Join-Path $PSScriptRoot 'prepare.py') --out $OutputDirectory --adapter $AdapterCandidate
if ($LASTEXITCODE -ne 0) { throw 'prepare failed; preserve output' }
$validationRoot = (Resolve-Path -LiteralPath $OutputDirectory).Path
$runSource = Join-Path $validationRoot 'source'
$runner = Join-Path $runSource 'tools/group2-reminder-qa/native.py'
$env:CARGO_TARGET_DIR = Join-Path $validationRoot 'target'
& $rustCargo build --manifest-path (Join-Path $runSource 'tools/group2-reminder-qa/Cargo.toml') --offline --locked --jobs 1 *> (Join-Path $validationRoot 'build.log')
$buildExit = $LASTEXITCODE
@{command=@($rustCargo,'build','--manifest-path',(Join-Path $runSource 'tools/group2-reminder-qa/Cargo.toml'),'--offline','--locked','--jobs','1');exit=$buildExit;target=$env:CARGO_TARGET_DIR} | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $validationRoot 'build-receipt.json') -Encoding utf8
if ($buildExit -ne 0) { throw 'build failed; preserve output' }
$productExe = Join-Path $env:CARGO_TARGET_DIR 'debug/harbor-group2-reminder-qa.exe'
$env:CARGO_TARGET_DIR = Join-Path $validationRoot 'target-original'
& $rustCargo build --manifest-path (Join-Path $validationRoot 'original/Cargo.toml') --offline --jobs 1 *> (Join-Path $validationRoot 'original-build.log')
$originalExit = $LASTEXITCODE
@{command=@($rustCargo,'build','--manifest-path',(Join-Path $validationRoot 'original/Cargo.toml'),'--offline','--jobs','1');exit=$originalExit;target=$env:CARGO_TARGET_DIR} | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $validationRoot 'original-build-receipt.json') -Encoding utf8
if ($originalExit -ne 0) { throw 'original build failed; preserve output' }
$originalExe = Join-Path $env:CARGO_TARGET_DIR 'debug/harbor-d09-original-replay.exe'
python $runner regression --out (Join-Path $validationRoot 'regression') --cargo $rustCargo --manifest (Join-Path $validationRoot 'workspace/Cargo.toml') --target (Join-Path $validationRoot 'target-regression')
if ($LASTEXITCODE -ne 0) { throw 'regression failed; preserve output' }
python $runner original-replay --out (Join-Path $validationRoot 'original-replay') --exe $productExe --original $originalExe
if ($LASTEXITCODE -ne 0) { throw 'original replay failed; preserve output' }
python $runner checks --out (Join-Path $validationRoot 'original-checks') --exe $productExe
if ($LASTEXITCODE -ne 0) { throw 'original native checks failed; preserve output' }
python $runner style --out (Join-Path $validationRoot 'todo-style') --exe $productExe
if ($LASTEXITCODE -ne 0) { throw 'public Todo style consumers failed; preserve output' }
python $runner native --out (Join-Path $validationRoot 'native') --exe $productExe
if ($LASTEXITCODE -ne 0) { throw 'native reminder/music production failed; preserve output' }
Write-Output "PASS D09 current validation: $validationRoot"
