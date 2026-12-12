param([ValidateSet('test','native','format','restart','instances')][string]$Mode='test')
$ErrorActionPreference='Stop'
$qa=$PSScriptRoot
$repo=[IO.Path]::GetFullPath((Join-Path $qa '..\..'))
$env:CARGO_BUILD_TARGET='x86_64-pc-windows-msvc'
$env:CARGO_TARGET_DIR=Join-Path $qa 'target'
$env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER='C:\Users\GYP\.rustup\toolchains\stable-x86_64-pc-windows-msvc\lib\rustlib\x86_64-pc-windows-msvc\bin\rust-lld.exe'
$env:RUSTFLAGS='-C linker-flavor=lld-link'
$env:LOCALAPPDATA=Join-Path $qa 'profile'
$env:TEMP=Join-Path $qa 'tmp'
$env:TMP=$env:TEMP
$env:PYTHONUTF8='1'
foreach($path in @($env:LOCALAPPDATA,$env:TEMP,(Join-Path $qa 'receipts'))){[void][IO.Directory]::CreateDirectory($path)}
Set-Location -LiteralPath $repo
python (Join-Path $qa 'run.py') $Mode
exit $LASTEXITCODE
