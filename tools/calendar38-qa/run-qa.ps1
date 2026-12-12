param([ValidateSet('Test','Check','Doc','Example','SelfCheck')][string]$Stage = 'Test')
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$qaRoot = $PSScriptRoot
$copyRoot = [IO.Path]::GetFullPath((Join-Path $qaRoot '..\..'))
$rustRoot = (& rustc --print sysroot).Trim()
$lldPath = Join-Path $rustRoot 'lib\rustlib\x86_64-pc-windows-msvc\bin\rust-lld.exe'
if (-not (Test-Path -LiteralPath $lldPath -PathType Leaf)) { throw "Missing toolchain LLD: $lldPath" }
$env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER = $lldPath
$env:RUSTFLAGS = '-C linker-flavor=lld-link'
$env:CARGO_BUILD_TARGET = 'x86_64-pc-windows-msvc'
$env:CARGO_TARGET_DIR = Join-Path $qaRoot 'target-lld'
$env:CARGO_INCREMENTAL = '0'
$env:TEMP = Join-Path $qaRoot 'runtime-temp'
$env:TMP = $env:TEMP
$env:LOCALAPPDATA = Join-Path $qaRoot 'profile'
$logRoot = Join-Path $qaRoot 'receipts'
New-Item -ItemType Directory -Path $env:TEMP,$env:LOCALAPPDATA,$logRoot -Force | Out-Null
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss-fff'
$log = Join-Path $logRoot "$Stage-$stamp.log"
$command = 'cargo'
[string[]]$nativeArgs = @(switch ($Stage) {
    'Test' { @('test','-p','harbor-calendar-widget','--lib','--offline','--locked','-j2','--','--test-threads=2') }
    'Check' { @('check','-p','harbor-calendar-widget','--all-targets','--offline','--locked','-j2') }
    'Doc' { @('test','-p','harbor-calendar-widget','--doc','--offline','--locked','-j2','--','--test-threads=2') }
    'Example' { @('build','-p','harbor-calendar-widget','--example','calendar38','--offline','--locked','-j2') }
    'SelfCheck' {
        $command = Join-Path $env:CARGO_TARGET_DIR 'x86_64-pc-windows-msvc\debug\examples\calendar38.exe'
        @('--self-check')
    }
})
if ($Stage -eq 'SelfCheck' -and ($nativeArgs.Count -ne 1 -or $nativeArgs[0] -ne '--self-check')) {
    throw 'Invalid hidden self-check argument vector'
}
$watch = [Diagnostics.Stopwatch]::StartNew()
Push-Location -LiteralPath $copyRoot
try {
    & $command @nativeArgs 2>&1 | Tee-Object -FilePath $log
    $resultCode = $LASTEXITCODE
} finally { Pop-Location; $watch.Stop() }
$receipt = [ordered]@{
    stage=$Stage; cwd=$copyRoot; command=$command; arguments=$nativeArgs;
    exit_code=$resultCode; elapsed_ms=$watch.ElapsedMilliseconds; log=$log;
    toolchain=(& rustc -vV | Out-String).Trim(); linker=$lldPath;
    rustflags=$env:RUSTFLAGS; target=$env:CARGO_TARGET_DIR;
    temp=$env:TEMP; timestamp=(Get-Date -Format o)
}
$receipt | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $logRoot "$Stage-$stamp.json") -Encoding utf8
exit $resultCode
