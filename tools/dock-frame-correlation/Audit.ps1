#requires -Version 5.1
[CmdletBinding()]
param([Parameter(Mandatory=$true)][string]$LumeRoot,
      [Parameter(Mandatory=$true)][string]$GlassRoot,
      [Parameter(Mandatory=$true)][string]$OutputReport)
$ErrorActionPreference='Stop'
if(Test-Path -LiteralPath $OutputReport) {throw 'new_output_report_required'}
$specs=@(
    @{project='01_Lume';root=$LumeRoot;path='native-rebuild/platform/windows/material/glass-capture.h';pattern='CreateForWindow|CreateFreeThreaded|FrameArrived|frame.Surface|frame.Close|session.Close|pool.Close'},
    @{project='01_Lume';root=$LumeRoot;path='native-rebuild/platform/windows/dock/dock_window.cpp';pattern='RECT ScreenRect|barSurface.Compose|iconSurface.Present'},
    @{project='01_Lume';root=$LumeRoot;path='native-rebuild/tests/unit/launchpad_screen_capture.h';pattern='DuplicateOutput|AcquireNextFrame|LastPresentTime'},
    @{project='02_GlassBoard';root=$GlassRoot;path='src/GlassBoard/GlassCapture.cs';pattern='PreviewFrame|PrintWindowOnSta|PrintWindow\(hwnd|done.Wait'},
    @{project='02_GlassBoard';root=$GlassRoot;path='src/GlassBoard/DockWindow.cs';pattern='CaptureThumb\(|PrintWindow\(handle|DwmRegisterThumbnail|DwmUpdateThumbnailProperties|CompositionTarget.Rendering'},
    @{project='02_GlassBoard';root=$GlassRoot;path='src/GlassBoard/VideoWallpaper.cs';pattern='CapturePreviewAsync|PreviewFrame\('}
)
$rows=@()
foreach($s in $specs) {
    $path=Join-Path $s.root $s.path;$stream=[IO.File]::OpenRead($path);$a=[Security.Cryptography.SHA256]::Create()
    try {$sha=[BitConverter]::ToString($a.ComputeHash($stream)).Replace('-','').ToLowerInvariant()} finally {$a.Dispose();$stream.Dispose()}
    $lines=[IO.File]::ReadAllLines([IO.Path]::GetFullPath($path));$hits=@()
    for($n=0;$n -lt $lines.Length;$n++) {if($lines[$n] -match $s.pattern) {$hits+=@{line=($n+1);text=$lines[$n].Trim()}}}
    $rows+=@{project=$s.project;relative_path=$s.path;sha256=$sha;matches=$hits}
}
$record=@{schema=1;references=$rows;recorded_at=[DateTimeOffset]::Now.ToString('o')}
$json=$record|ConvertTo-Json -Depth 8
[IO.File]::WriteAllText([IO.Path]::GetFullPath($OutputReport),$json,[Text.UTF8Encoding]::new($false));$json
