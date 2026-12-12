#requires -Version 5.1
Set-StrictMode -Version 2.0
$ErrorActionPreference = 'Stop'
$script:Fields = [ordered]@{
    clean_win11 = [ordered]@{ clean_x64_installation='bool'; launched='bool'; normal_exit='bool'; portable_removed='bool'; taskbar_and_notification_area_usable='bool' }
    mixed_dpi_high_refresh = [ordered]@{ physical_displays='bool'; first_scale_percent='int'; second_scale_percent='int'; first_hz='real'; second_hz='real'; correct_click_targets_on_both='bool'; tray_menu_and_text_visible_on_both='bool'; fullscreen_yielded_and_restored='bool' }
    real_sleep = [ordered]@{ machine_slept_and_woke='bool'; dock_redraw='bool'; tray_usable='bool'; countdown_alerts='int'; repeated_alerts_after_restart='int'; paused_time_preserved='bool' }
    third_party_tray = [ordered]@{ third_party_item_selected='bool'; application_menu_opened='bool'; escape_restored_focus='bool' }
    wifi = [ordered]@{ physical_adapter='bool'; refresh_succeeded='bool'; system_settings_checked='bool'; dock_count='int'; settings_count='int' }
    classic_bluetooth = [ordered]@{ physical_adapter='bool'; refresh_succeeded='bool'; system_settings_checked='bool'; dock_count='int'; settings_count='int'; classic_devices_only='bool' }
}
$script:Format = 'HarborDock.physical-field-sheet.v1'

function Initialize-FSNative {
    if (-not ('HarborDock.FieldSheetV1.Json' -as [type])) {
        try { Add-Type -Path (Join-Path $PSScriptRoot 'FieldSheet.Native.cs') -ErrorAction Stop }
        catch { throw 'FIELD_RUNTIME_INIT' }
    }
}
function Get-FSProof([string]$Preview) {
    # These are published EXE hashes, never supplied by an input sheet or a caller.
    switch -CaseSensitive ($Preview) {
        '25' { return [ordered]@{version='HarborDesk Dock 0.6.0-preview.25'; binary_sha256='f5e777f8c582e6db3236fc5af117a5a0f0c545c53212dbe76dfd6915ce5ea773'} }
        '24' { return [ordered]@{version='HarborDesk Dock 0.6.0-preview.24'; binary_sha256='c0e0665e640337b65a168e17ec02b6f7fb43ed617b120f31a31c2468bdb598a1'} }
        default { throw 'FIELD_PREVIEW' }
    }
}
function Resolve-FSPath([string]$Path) {
    if ([string]::IsNullOrWhiteSpace($Path)) { throw 'FIELD_PATH' }
    try {
        if ((Get-Location).Provider.Name -cne 'FileSystem') { throw 'FIELD_PATH' }
        $full = [IO.Path]::GetFullPath([IO.Path]::Combine((Get-Location).ProviderPath, $Path))
        if ($full -notmatch '^[A-Za-z]:[\\/]' -or $full.Substring(2).Contains(':')) { throw 'FIELD_PATH' }
        $cursor = [IO.Path]::GetPathRoot($full)
        foreach ($part in $full.Substring($cursor.Length).Split([char[]]'\/')) {
            if ($part.Length -eq 0 -or $part.EndsWith('.') -or $part.EndsWith(' ')) { throw 'FIELD_PATH' }
            if ($part.Split('.')[0] -match '^(?i:CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])$') { throw 'FIELD_PATH' }
            $cursor = [IO.Path]::Combine($cursor, $part)
            if ([IO.File]::Exists($cursor) -or [IO.Directory]::Exists($cursor)) {
                if (([IO.File]::GetAttributes($cursor) -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw 'FIELD_PATH' }
            }
        }
        return $full
    } catch { throw 'FIELD_PATH' }
}
function Read-FSJson([string]$Path) {
    Initialize-FSNative
    $full = Resolve-FSPath $Path
    try { return ,([HarborDock.FieldSheetV1.Json]::ReadFile($full)) }
    catch { throw 'FIELD_JSON_INVALID' }
}
function Parse-FSJson([string]$Text) {
    Initialize-FSNative
    try { return ,([HarborDock.FieldSheetV1.Json]::Parse($Text)) }
    catch { throw 'FIELD_JSON_INVALID' }
}
function Assert-FSKeys($Map, [string[]]$Keys) {
    if ($Map -isnot [Collections.IDictionary] -or $Map.Count -ne $Keys.Count) { throw 'FIELD_SCHEMA_KEYS' }
    foreach ($key in $Keys) { if (@($Map.Keys) -cnotcontains $key) { throw 'FIELD_SCHEMA_KEYS' } }
}
function Write-FSNew([string]$Path, $Value) {
    Initialize-FSNative
    $full = Resolve-FSPath $Path
    if ([IO.File]::Exists($full) -or [IO.Directory]::Exists($full)) { throw 'FIELD_OUTPUT_EXISTS' }
    if (-not [IO.Directory]::Exists([IO.Path]::GetDirectoryName($full))) { throw 'FIELD_OUTPUT_PARENT' }
    try { [HarborDock.FieldSheetV1.Json]::WriteNew($full, (ConvertTo-Json -InputObject $Value -Depth 12)) }
    catch {
        if ([IO.File]::Exists($full) -or [IO.Directory]::Exists($full)) { throw 'FIELD_OUTPUT_EXISTS' }
        throw 'FIELD_OUTPUT_WRITE'
    }
}
function Open-FSExe([string]$Path, $Proof) {
    Initialize-FSNative
    $full = Resolve-FSPath $Path
    if ([IO.Path]::GetFileName($full) -ine 'HarborDock.exe') { throw 'FIELD_EXE_NAME' }
    try { return New-Object HarborDock.FieldSheetV1.VerifiedExecutable($full, $Proof.binary_sha256) }
    catch { throw 'FIELD_EXE_MISMATCH' }
}
function New-FSRow($Spec) {
    $values = [ordered]@{}
    foreach ($key in $Spec.Keys) { $values[$key] = $null }
    return [ordered]@{ status='not_tested'; values=$values }
}
function New-FSTemplate($Proof) {
    $checks = [ordered]@{}
    foreach ($key in $script:Fields.Keys) { $checks[$key] = New-FSRow $script:Fields[$key] }
    return [ordered]@{ format=$script:Format; candidate=[ordered]@{version=$Proof.version; expected_sha256=$Proof.binary_sha256};
        target=[ordered]@{actual_exe_sha256=$null; windows_client=$null; build=$null; architecture=$null; observed_on=$null}; checks=$checks }
}
function Test-FSInteger($Value) {
    return (($Value -is [int] -or $Value -is [long]) -and $Value -ge 0 -and $Value -le 100000)
}
function Assert-FSTarget($Target, $Proof) {
    Assert-FSKeys $Target @('actual_exe_sha256','windows_client','build','architecture','observed_on')
    $present = @($Target.Values | Where-Object { $null -ne $_ }).Count
    if ($present -eq 0) { return $false }
    if ($present -ne 5 -or $Target['actual_exe_sha256'] -cne $Proof.binary_sha256 -or
        @('Windows 10','Windows 11') -cnotcontains $Target['windows_client'] -or
        -not (Test-FSInteger $Target['build']) -or $Target['build'] -lt 10240 -or $Target['build'] -gt 99999 -or
        @('x64','arm64','x86') -cnotcontains $Target['architecture'] -or
        $Target['observed_on'] -isnot [string] -or $Target['observed_on'] -cnotmatch '^[0-9]{4}-[0-9]{2}-[0-9]{2}$') { throw 'FIELD_TARGET' }
    try { [void][DateTime]::ParseExact($Target['observed_on'],'yyyy-MM-dd',[Globalization.CultureInfo]::InvariantCulture,[Globalization.DateTimeStyles]::None) }
    catch { throw 'FIELD_TARGET_DATE' }
    return $true
}
function Get-FSEvaluation([string]$Name, $V, $Target) {
    $configured=$false; $ok=$false
    switch -CaseSensitive ($Name) {
        'clean_win11' {
            $configured=($Target['windows_client'] -ceq 'Windows 11' -and $Target['build'] -ge 22000 -and $Target['architecture'] -ceq 'x64' -and $V['clean_x64_installation'])
            $ok=($V['clean_x64_installation'] -and $V['launched'] -and $V['normal_exit'] -and $V['portable_removed'] -and $V['taskbar_and_notification_area_usable'])
        }
        'mixed_dpi_high_refresh' {
            foreach ($key in @('first_scale_percent','second_scale_percent')) { if ($V[$key] -lt 50 -or $V[$key] -gt 1000) { throw 'FIELD_DISPLAY_RANGE' } }
            foreach ($key in @('first_hz','second_hz')) { if ($V[$key] -lt 1 -or $V[$key] -gt 2000) { throw 'FIELD_DISPLAY_RANGE' } }
            $configured=($V['physical_displays'] -and $V['first_scale_percent'] -ne $V['second_scale_percent'] -and ($V['first_hz'] -gt 60 -or $V['second_hz'] -gt 60))
            $ok=($V['correct_click_targets_on_both'] -and $V['tray_menu_and_text_visible_on_both'] -and $V['fullscreen_yielded_and_restored'])
        }
        'real_sleep' {
            $configured=$V['machine_slept_and_woke']
            $ok=($V['dock_redraw'] -and $V['tray_usable'] -and $V['paused_time_preserved'] -and $V['countdown_alerts'] -eq 1 -and $V['repeated_alerts_after_restart'] -eq 0)
        }
        'third_party_tray' { $configured=$V['third_party_item_selected']; $ok=($V['application_menu_opened'] -and $V['escape_restored_focus']) }
        default {
            $configured=($V['physical_adapter'] -and $V['system_settings_checked'] -and ($Name -cne 'classic_bluetooth' -or $V['classic_devices_only']))
            $ok=($V['refresh_succeeded'] -and $V['dock_count'] -eq $V['settings_count'])
        }
    }
    if (-not $configured) { return 'required_conditions_missing' }
    if ($ok) { return 'observed_pass_for_review' }
    return 'observed_failure'
}
function Get-FSReview($Sheet, $Proof) {
    Assert-FSKeys $Sheet @('format','candidate','target','checks')
    if ($Sheet['format'] -cne $script:Format) { throw 'FIELD_FORMAT' }
    Assert-FSKeys $Sheet['candidate'] @('version','expected_sha256')
    if ($Sheet['candidate']['version'] -cne $Proof.version -or $Sheet['candidate']['expected_sha256'] -cne $Proof.binary_sha256) { throw 'FIELD_CANDIDATE' }
    $bound=Assert-FSTarget $Sheet['target'] $Proof
    Assert-FSKeys $Sheet['checks'] @($script:Fields.Keys)
    $results=[ordered]@{}
    foreach ($name in $script:Fields.Keys) {
        $row=$Sheet['checks'][$name]; $spec=$script:Fields[$name]
        Assert-FSKeys $row @('status','values'); Assert-FSKeys $row['values'] @($spec.Keys)
        if (@('not_tested','unavailable','observed_on_hardware') -cnotcontains $row['status']) { throw 'FIELD_STATUS' }
        $vals=$row['values']
        if ($row['status'] -cne 'observed_on_hardware') {
            foreach ($key in $spec.Keys) { if ($null -ne $vals[$key]) { throw 'FIELD_UNOBSERVED_VALUES' } }
            $results[$name]=$row['status']; continue
        }
        if (-not $bound) { throw 'FIELD_TARGET_REQUIRED' }
        foreach ($key in $spec.Keys) {
            $v=$vals[$key]
            if (@('wifi','classic_bluetooth') -ccontains $name) {
                if (($key -ceq 'dock_count' -and $vals['refresh_succeeded'] -is [bool] -and -not $vals['refresh_succeeded']) -or
                    ($key -ceq 'settings_count' -and $vals['system_settings_checked'] -is [bool] -and -not $vals['system_settings_checked'])) {
                    if ($null -ne $v) { throw 'FIELD_RADIO_NULL' }; continue
                }
            }
            $valid=$false
            switch ($spec[$key]) {
                'bool' { $valid=($v -is [bool]) }
                'int' { $valid=Test-FSInteger $v }
                'real' { $valid=(($v -is [double] -or $v -is [single] -or $v -is [int] -or $v -is [long]) -and -not [double]::IsNaN([double]$v) -and -not [double]::IsInfinity([double]$v)) }
            }
            if (-not $valid) { throw 'FIELD_VALUE_TYPE' }
        }
        $results[$name]=Get-FSEvaluation $name $vals $Sheet['target']
    }
    return [ordered]@{candidate=[ordered]@{version=$Proof.version; expected_sha256=$Proof.binary_sha256}; by_check=$results}
}

function New-HarborFieldSheet {
    [CmdletBinding()] param([string]$Preview='25', [string]$ExePath, [string]$OutputSheet)
    $proof=Get-FSProof $Preview; $exe=Open-FSExe $ExePath $proof
    try {
        $sheet=New-FSTemplate $proof
        $sheet['target']=[HarborDock.FieldSheetV1.Host]::Read($exe.Sha256)
        $review=Get-FSReview $sheet $proof
        Write-FSNew $OutputSheet $sheet
        return $review
    } finally { $exe.Dispose() }
}
function Set-HarborFieldObservation {
    [CmdletBinding()] param([string]$Preview='25', [string]$ExePath, [string]$InputSheet, [string]$OutputSheet,
        [string]$Check, [string]$Status, [string]$ValuesJson, [string]$ValuesFile, [switch]$PhysicalObservation)
    $proof=Get-FSProof $Preview
    if (@($script:Fields.Keys) -cnotcontains $Check) { throw 'FIELD_CHECK' }
    if (@('not_tested','unavailable','observed_on_hardware') -cnotcontains $Status) { throw 'FIELD_STATUS' }
    if ($Status -ceq 'observed_on_hardware' -and -not $PhysicalObservation) { throw 'FIELD_PHYSICAL_CONFIRMATION' }
    if ((Resolve-FSPath $InputSheet) -ieq (Resolve-FSPath $OutputSheet)) { throw 'FIELD_OUTPUT_EXISTS' }
    if ($ValuesJson -and $ValuesFile) { throw 'FIELD_VALUES_SOURCE' }
    $sheet=Read-FSJson $InputSheet; [void](Get-FSReview $sheet $proof)
    $row=New-FSRow $script:Fields[$Check]; $row['status']=$Status
    if ($ValuesJson) { $row['values']=Parse-FSJson $ValuesJson }
    elseif ($ValuesFile) { $row['values']=Read-FSJson $ValuesFile }
    elseif ($Status -ceq 'observed_on_hardware') { throw 'FIELD_VALUES_REQUIRED' }
    $exe=Open-FSExe $ExePath $proof
    try {
        $actual=[HarborDock.FieldSheetV1.Host]::Read($exe.Sha256)
        $previousObserved=$false
        foreach ($name in $script:Fields.Keys) { if ($sheet['checks'][$name]['status'] -ceq 'observed_on_hardware') { $previousObserved=$true } }
        if ($previousObserved) {
            foreach ($key in $actual.Keys) { if ($sheet['target'][$key] -cne $actual[$key]) { throw 'FIELD_TARGET_CHANGED' } }
        }
        $sheet['target']=$actual; $sheet['checks'][$Check]=$row
        $review=Get-FSReview $sheet $proof
        Write-FSNew $OutputSheet $sheet
        return $review
    } finally { $exe.Dispose() }
}
function Test-HarborFieldSheet {
    [CmdletBinding()] param([string]$Preview='25', [string]$InputSheet, [string]$OutputReview)
    $review=Get-FSReview (Read-FSJson $InputSheet) (Get-FSProof $Preview)
    if ($OutputReview) { Write-FSNew $OutputReview $review }
    return $review
}
function Test-HarborFieldPair {
    [CmdletBinding()] param([string]$Exe25, [string]$Exe24)
    $a=$null; $b=$null
    try {
        $a=Open-FSExe $Exe25 (Get-FSProof '25'); $b=Open-FSExe $Exe24 (Get-FSProof '24')
        return [ordered]@{format='HarborDock.field-pair-hashes.v1'; executed=$false;
            candidate=[ordered]@{preview=25; sha256=$a.Sha256; bytes=$a.Bytes}; previous=[ordered]@{preview=24; sha256=$b.Sha256; bytes=$b.Bytes}}
    } finally { if ($null -ne $b) { $b.Dispose() }; if ($null -ne $a) { $a.Dispose() } }
}
function Get-HarborFieldGuide {
    [CmdletBinding()] param([string]$Check)
    if ($Check -and @($script:Fields.Keys) -cnotcontains $Check) { throw 'FIELD_CHECK' }
    $names=if ($Check) { @($Check) } else { @($script:Fields.Keys) }
    $descriptions=@{
        clean_win11='干净 Windows 11 x64：启动、正常退出、移除便携目录后任务栏和通知区仍可用。'
        mixed_dpi_high_refresh='两块真实显示器：分别填缩放百分比和 Hz，检查两边点击、菜单文字及全屏让位/恢复。'
        real_sleep='机器真正睡眠再唤醒：填写提醒次数、重启后重复次数，检查重绘、托盘和暂停时间。'
        third_party_tray='选择第三方应用托盘项：检查应用菜单能打开，Escape 后焦点恢复。'
        wifi='真实 Wi-Fi：手工刷新并与系统设置核对数量；失败填 null，成功空列表填 0。'
        classic_bluetooth='真实经典蓝牙：仅计经典设备，排除 BLE；手工核对刷新和设置数量。'
    }
    $rows=[ordered]@{}
    foreach ($name in $names) { $rows[$name]=[ordered]@{description=$descriptions[$name];types=$script:Fields[$name]; blank_values=(New-FSRow $script:Fields[$name])['values']} }
    return [ordered]@{
        title='HarborDock 六项人工现场记录'
        steps=@('先 verify-pair 核对已解压的 .25/.24 EXE；工具不启动产品。',
                'new 创建六项均为 not_tested 的新表；系统信息来自当前机器。',
                '实际操作后，record 逐项写到新文件；observed_on_hardware 必须加 -PhysicalObservation 并明确填齐实际值。',
                '未测用 not_tested；当前条件无法提供用 unavailable，两者所有值保持 null。',
                'review 计算每项结果；observed_pass_for_review 表示这一项记录满足条件，仍由主控审阅。')
        radio='无线刷新失败时 dock_count=null；没有读取设置数量时 settings_count=null；成功读到空列表才是 0。'
        privacy='仅接受列出的布尔值、数值和固定元数据；不填写 SSID、设备地址、用户名或自由文本。'
        physical='模拟、隐藏自检、录制回放不能填为 observed_on_hardware；六项必须分别由人工观察。'
        checks=$rows
    }
}
Export-ModuleMember -Function New-HarborFieldSheet,Set-HarborFieldObservation,Test-HarborFieldSheet,Test-HarborFieldPair,Get-HarborFieldGuide
