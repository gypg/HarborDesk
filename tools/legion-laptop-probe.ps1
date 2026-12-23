#Requires -Version 5.1
<#
.SYNOPSIS
    HarborDock 笔记本（含拯救者等高刷/双显卡机型）一键硬件与兼容性体检探针。
.DESCRIPTION
    只读采集本机型号、CPU、双显卡、多屏分辨率/刷新率/DPI、电池状态、Wi-Fi/蓝牙适配器、
    WebView2 Runtime 以及可选 HarborDock.exe 自检结果，输出脱敏 JSON 报告供精准适配。
#>
param(
    [string]$HarborDockExe = "",
    [string]$OutPath = ""
)

$ErrorActionPreference = "SilentlyContinue"

if ([string]::IsNullOrWhiteSpace($OutPath)) {
    $stamp = Get-Date -Format "yyyyMMdd-HHmmss"
    $OutPath = Join-Path (Get-Location) "harbordock-laptop-probe-$stamp.json"
}

$cs = Get-CimInstance Win32_ComputerSystem
$os = Get-CimInstance Win32_OperatingSystem
$cpu = Get-CimInstance Win32_Processor | Select-Object -First 1
function Get-GpuKind([string]$name) {
    $l = "$name".ToLowerInvariant()
    if ($l -match 'gameviewer|mumu|parsec|virtual|indirect|spacedesk|mirage|basic display|oray|sunshine|idd') { return 'virtual' }
    if ($l -match 'nvidia|geforce|rtx|gtx|quadro|radeon rx|radeon pro|arc a|arc b') { return 'dgpu' }
    if ($l -match 'intel|uhd graphics|iris|hd graphics|radeon\(tm\) graphics|amd radeon graphics|vega') { return 'igpu' }
    return 'other'
}
$gpus = @(Get-CimInstance Win32_VideoController | ForEach-Object {
    [ordered]@{
        name = $_.Name
        kind = (Get-GpuKind $_.Name)
        driverVersion = $_.DriverVersion
        adapterRamMB = if ($_.AdapterRAM) { [math]::Round($_.AdapterRAM / 1MB, 0) } else { 0 }
        currentResolution = if ($_.CurrentHorizontalResolution -and $_.CurrentVerticalResolution) { "$($_.CurrentHorizontalResolution)x$($_.CurrentVerticalResolution)" } else { "" }
        currentRefreshRate = $_.CurrentRefreshRate
        maxRefreshRate = $_.MaxRefreshRate
        status = $_.Status
    }
})

$batteries = @(Get-CimInstance Win32_Battery | ForEach-Object {
    [ordered]@{
        name = $_.Name
        status = $_.BatteryStatus
        estimatedChargeRemaining = $_.EstimatedChargeRemaining
        designVoltage = $_.DesignVoltage
    }
})

Add-Type -AssemblyName System.Windows.Forms
$sessionId = [System.Diagnostics.Process]::GetCurrentProcess().SessionId
$screens = @([System.Windows.Forms.Screen]::AllScreens | ForEach-Object {
    [ordered]@{
        deviceName = $_.DeviceName
        primary = $_.Primary
        bounds = "$($_.Bounds.X),$($_.Bounds.Y) $($_.Bounds.Width)x$($_.Bounds.Height)"
        workingArea = "$($_.WorkingArea.X),$($_.WorkingArea.Y) $($_.WorkingArea.Width)x$($_.WorkingArea.Height)"
        bitsPerPixel = $_.BitsPerPixel
    }
})
$wmiPanels = @(Get-CimInstance -Namespace root\wmi -ClassName WmiMonitorBasicDisplayParams -ErrorAction SilentlyContinue | ForEach-Object {
    [ordered]@{
        instanceName = $_.InstanceName
        active = $_.Active
        widthCm = $_.MaxHorizontalImageSize
        heightCm = $_.MaxVerticalImageSize
    }
})
$wmiBrightness = @(Get-CimInstance -Namespace root\wmi -ClassName WmiMonitorBrightness -ErrorAction SilentlyContinue | ForEach-Object {
    [ordered]@{
        instanceName = $_.InstanceName
        active = $_.Active
        currentBrightness = $_.CurrentBrightness
        levels = $_.Levels
    }
})
$overlayProcs = @(Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.ProcessName -match 'GamePP|RTSS|GameViewer' } | Select-Object -ExpandProperty ProcessName -Unique)

$wifi = @(Get-NetAdapter -ErrorAction SilentlyContinue | Where-Object { $_.InterfaceDescription -match 'Wi-Fi|Wireless|WLAN|AX|802\.11' } | ForEach-Object {
    [ordered]@{ name = $_.Name; desc = $_.InterfaceDescription; status = "$($_.Status)" }
})

$bt = @(Get-PnpDevice -Class Bluetooth -ErrorAction SilentlyContinue | Where-Object { $_.Status -eq 'OK' } | Select-Object -First 8 | ForEach-Object {
    [ordered]@{ friendlyName = $_.FriendlyName; status = $_.Status }
})

$wv2RegPaths = @(
    "HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
    "HKCU:\SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
)
$wv2Version = ""
foreach ($rp in $wv2RegPaths) {
    if (Test-Path $rp) {
        $pv = (Get-ItemProperty $rp).pv
        if ($pv) { $wv2Version = "$pv"; break }
    }
}

$harborChecks = $null
if (-not [string]::IsNullOrWhiteSpace($HarborDockExe) -and (Test-Path -LiteralPath $HarborDockExe)) {
    function Invoke-GuiCli([string]$exePath, [string]$cliArg) {
        $psi = New-Object System.Diagnostics.ProcessStartInfo
        $psi.FileName = $exePath
        $psi.Arguments = $cliArg
        $psi.UseShellExecute = $false
        $psi.CreateNoWindow = $true
        $psi.RedirectStandardOutput = $true
        $psi.RedirectStandardError = $true
        $psi.StandardOutputEncoding = [System.Text.Encoding]::UTF8
        $psi.StandardErrorEncoding = [System.Text.Encoding]::UTF8
        $proc = [System.Diagnostics.Process]::Start($psi)
        $so = $proc.StandardOutput.ReadToEnd()
        $se = $proc.StandardError.ReadToEnd()
        $proc.WaitForExit(15000) | Out-Null
        [ordered]@{ exitCode = $proc.ExitCode; stdout = $so.Trim(); stderr = $se.Trim() }
    }
    $verRes = Invoke-GuiCli $HarborDockExe "--version"
    $scopeRes = Invoke-GuiCli $HarborDockExe "--support-scope"
    $studioRes = Invoke-GuiCli $HarborDockExe "--studio-check"
    $harborChecks = [ordered]@{
        version = $verRes.stdout
        supportScope = $scopeRes.stdout
        studioCheckExitCode = $studioRes.exitCode
        studioCheckOutput = $studioRes.stdout
        studioCheckError = $studioRes.stderr
    }
}

$report = [ordered]@{
    collectedAt = (Get-Date).ToString("o")
    machine = [ordered]@{
        manufacturer = $cs.Manufacturer
        model = $cs.Model
        totalMemoryGB = [math]::Round($cs.TotalPhysicalMemory / 1GB, 1)
    }
    os = [ordered]@{
        caption = $os.Caption
        version = $os.Version
        buildNumber = $os.BuildNumber
        arch = $os.OSArchitecture
    }
    cpu = [ordered]@{
        name = $cpu.Name
        cores = $cpu.NumberOfCores
        logicalProcessors = $cpu.NumberOfLogicalProcessors
    }
    gpus = $gpus
    displays = $screens
    sessionId = $sessionId
    wmiPanels = $wmiPanels
    wmiBrightness = $wmiBrightness
    overlayProcesses = $overlayProcs
    batteries = $batteries
    wifiAdapters = $wifi
    bluetoothDevices = $bt
    webview2Version = $wv2Version
    harborDockChecks = $harborChecks
}

$report | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $OutPath -Encoding utf8
Write-Host "HarborDock 笔记本硬件体检报告已生成：$OutPath" -ForegroundColor Green
