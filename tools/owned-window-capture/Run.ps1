#requires -Version 5.1
[CmdletBinding()]
param([Parameter(Mandatory=$true)][string]$BuildDirectory,
      [Parameter(Mandatory=$true)][string]$OutputDirectory,
      [switch]$ToolWindowControl)
$ErrorActionPreference='Stop'
function Hash-File([string]$Path) {
    $s=[IO.File]::OpenRead($Path);$a=[Security.Cryptography.SHA256]::Create()
    try {[BitConverter]::ToString($a.ComputeHash($s)).Replace('-','').ToLowerInvariant()} finally {$a.Dispose();$s.Dispose()}
}
$build=[IO.Path]::GetFullPath($BuildDirectory);$out=[IO.Path]::GetFullPath($OutputDirectory)
if(Test-Path -LiteralPath $out) {throw 'new_output_directory_required'}
$proof=Get-Content -LiteralPath (Join-Path $build 'build.json') -Raw | ConvertFrom-Json
$exe=Join-Path $build 'capture.exe'
if($proof.kind -ne 'owned-window-capture-build' -or (Hash-File $exe) -ne $proof.exe_sha256) {throw 'build_executable_hash_mismatch'}
$null=[IO.Directory]::CreateDirectory($out)
$info=New-Object Diagnostics.ProcessStartInfo
$info.FileName=$exe;$info.Arguments=$(if($ToolWindowControl){'--run-owned-toolwindow-control'}else{'--run-owned-fixture'});$info.UseShellExecute=$false;$info.CreateNoWindow=$true
$info.RedirectStandardOutput=$true;$info.RedirectStandardError=$true
foreach($key in @('LOCALAPPDATA','APPDATA','TEMP','TMP')) {
    $path=Join-Path $out $key;$null=[IO.Directory]::CreateDirectory($path);$info.EnvironmentVariables[$key]=$path
}
$process=New-Object Diagnostics.Process;$process.StartInfo=$info
$started=[DateTimeOffset]::Now
try {
    if(-not $process.Start()) {throw 'observer_start_failed'}
    $stdout=$process.StandardOutput.ReadToEndAsync();$stderr=$process.StandardError.ReadToEndAsync()
    $timeout=-not $process.WaitForExit(25000)
    if($timeout) {$process.Kill();$process.WaitForExit()}
    $raw=$stdout.GetAwaiter().GetResult();$err=$stderr.GetAwaiter().GetResult();$exit=$process.ExitCode
} finally {$process.Dispose()}
[IO.File]::WriteAllText((Join-Path $out 'frames.jsonl'),$raw,[Text.UTF8Encoding]::new($false))
[IO.File]::WriteAllText((Join-Path $out 'native.stderr'),$err,[Text.UTF8Encoding]::new($false))
$rows=@();foreach($line in ($raw -split '\r?\n')) {if($line) {$rows+=($line|ConvertFrom-Json)}}
$last=@($rows|Where-Object {$_.type -eq 'result'})
$passed=(-not $timeout -and $exit -eq 0 -and $last.Count -eq 1 -and $last[0].status -eq 'PASS_WINDOW_COMPOSITOR_ONLY')
$record=[ordered]@{schema=1;status=$(if($passed){'PASS_WINDOW_COMPOSITOR_ONLY'}else{'BLOCKED_OR_FAILED'});started_at=$started.ToString('o');finished_at=[DateTimeOffset]::Now.ToString('o');exe_sha256=$proof.exe_sha256;frames_sha256=(Hash-File (Join-Path $out 'frames.jsonl'));timed_out=$timeout;exit_code=$exit;images_written=0;physical_scanout=$false;native_result=$last;measurement=@($rows|Where-Object {$_.type -eq 'measurement'});cleanup=@($rows|Where-Object {$_.type -eq 'cleanup'});failures=@($rows|Where-Object {$_.type -eq 'failure'})}
[IO.File]::WriteAllText((Join-Path $out 'run.json'),($record|ConvertTo-Json -Depth 8),[Text.UTF8Encoding]::new($false))
$record|ConvertTo-Json -Depth 8
if(-not $passed) {exit 2}
