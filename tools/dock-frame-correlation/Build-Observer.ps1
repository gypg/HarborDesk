#requires -Version 5.1
[CmdletBinding()]
param([Parameter(Mandatory=$true)][string]$OutputDirectory)
$ErrorActionPreference='Stop'
function Hash-File([string]$Path) {
    $s=[IO.File]::OpenRead($Path); $a=[Security.Cryptography.SHA256]::Create()
    try { [BitConverter]::ToString($a.ComputeHash($s)).Replace('-','').ToLowerInvariant() }
    finally {$a.Dispose();$s.Dispose()}
}
$out=[IO.Path]::GetFullPath($OutputDirectory)
if(Test-Path -LiteralPath $out) {throw 'new_output_directory_required'}
$null=[IO.Directory]::CreateDirectory($out)
$vswhere=Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$vs=(& $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath)
if(-not $vs) {throw 'MSVC_build_tools_not_found'}
$vcvars=Join-Path $vs 'VC\Auxiliary\Build\vcvars64.bat'
$source=[IO.Path]::GetFullPath($PSScriptRoot)
$hashes=[ordered]@{}
foreach($name in @('observer.cpp','control.cpp','marker.hpp','marker_tests.cpp','target.hpp','wgc.hpp','Build-Observer.ps1')) {
    $hashes[$name]=Hash-File (Join-Path $source $name)
}
foreach($part in @('observer','control','marker_tests')) {
    $obj=Join-Path $out ($part+'.obj')
    $exe=Join-Path $out ($part+'.exe')
    $cpp=Join-Path $source ($part+'.cpp')
    $line='call "'+$vcvars+'" >nul && cl.exe /nologo /std:c++17 /Zc:__cplusplus /EHsc /O2 /MT /W4 /utf-8 /DWINVER=0x0A00 /D_WIN32_WINNT=0x0A00 /Fo"'+$obj+'" /Fe"'+$exe+'" "'+$cpp+'" /link /INCREMENTAL:NO /Brepro user32.lib gdi32.lib d3d11.lib dxgi.lib windowsapp.lib bcrypt.lib runtimeobject.lib ole32.lib dwmapi.lib'
    & $env:ComSpec /d /s /c $line 2>&1 | Out-File -LiteralPath (Join-Path $out ($part+'-build.log')) -Encoding utf8
    if($LASTEXITCODE -ne 0) {throw ($part+'_compile_failed')}
}
& (Join-Path $out 'marker_tests.exe') | Out-File -LiteralPath (Join-Path $out 'marker-tests.json') -Encoding utf8
if($LASTEXITCODE -ne 0) {throw 'marker_tests_failed'}
$tests=Get-Content -LiteralPath (Join-Path $out 'marker-tests.json') -Raw | ConvertFrom-Json
if($tests.status -ne 'PASS') {throw 'marker_tests_incomplete'}
foreach($name in $hashes.Keys) {if((Hash-File (Join-Path $source $name)) -ne $hashes[$name]) {throw 'source_changed_during_build'}}
$record=[ordered]@{schema=1;kind='dock-correlation-observer-build';network=$false;source_sha256=$hashes;control_sha256=(Hash-File (Join-Path $out 'control.exe'));exe_sha256=(Hash-File (Join-Path $out 'observer.exe'));marker_tests=$tests;host_version=$PSVersionTable.PSVersion.ToString();built_at=[DateTimeOffset]::Now.ToString('o')}
[IO.File]::WriteAllText((Join-Path $out 'build.json'),($record|ConvertTo-Json -Depth 8),[Text.UTF8Encoding]::new($false))
$record|ConvertTo-Json -Depth 8
