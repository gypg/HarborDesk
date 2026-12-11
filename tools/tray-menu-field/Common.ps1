#requires -Version 5.1
# Functions only. Dot-sourcing does not inspect windows or start observation.
Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'

function Stop-TrayCheck([string]$Code) { throw [InvalidOperationException]::new($Code) }

function Assert-TrayLocalPath([string]$Path, [bool]$MustExist) {
    $streamPart = $Path
    if ($Path.Length -ge 2 -and $Path[1] -eq ':') { $streamPart = $Path.Substring(2) }
    if ($streamPart.Contains(':')) { Stop-TrayCheck 'alternate_stream_path' }
    $full = [IO.Path]::GetFullPath($Path)
    if ($full.StartsWith('\\', [StringComparison]::Ordinal)) { Stop-TrayCheck 'local_file_required' }
    if ($full.Substring([IO.Path]::GetPathRoot($full).Length).Contains(':')) { Stop-TrayCheck 'alternate_stream_path' }
    $drive = [IO.DriveInfo]::new([IO.Path]::GetPathRoot($full))
    if ($drive.DriveType -notin @('Fixed', 'Removable', 'Ram')) { Stop-TrayCheck 'local_file_required' }
    $current = $full
    while ($current) {
        if ([IO.File]::Exists($current) -or [IO.Directory]::Exists($current)) {
            if (([IO.File]::GetAttributes($current) -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
                Stop-TrayCheck 'reparse_path'
            }
        }
        $current = [IO.Path]::GetDirectoryName($current)
    }
    if ($MustExist -and ![IO.File]::Exists($full)) { Stop-TrayCheck 'input_missing' }
    return $full
}

function Get-TraySha([string]$Path) {
    $file = [IO.File]::Open($Path, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
    try {
        if ($file.Length -gt 268435456) { Stop-TrayCheck 'input_too_large' }
        $sha = [Security.Cryptography.SHA256]::Create()
        try { return [BitConverter]::ToString($sha.ComputeHash($file)).Replace('-', '').ToLowerInvariant() }
        finally { $sha.Dispose() }
    } finally { $file.Dispose() }
}

function Import-TrayObserver {
    if (!('HarborDesk.TrayField.Observer' -as [type])) {
        $source = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'TrayMenuObserver.cs'), [Text.Encoding]::UTF8)
        Add-Type -TypeDefinition $source -ErrorAction Stop
    }
}

function New-TrayReport([bool]$Requested) {
    return [ordered]@{
        format = 'HarborDock.tray-menu-field-observation.v1'
        result = 'prepared'; reason = $null; observation_requested = $Requested
        exe_sha256 = $null; third_party_sha256 = $null
        candidate_file_matches = $null; third_party_file_matches = $null
        process_identity_checks = [ordered]@{control_center_process_matches=$null; third_party_process_matches=$null; shell_process_pinned=$null}
        sequence_complete = $false
        observed = [ordered]@{control_center=$false; shell_tray_focus=$false; native_popup=$false; selected_process_menu_owner=$false; menu_disappeared=$false; focus_returned=$false}
        owner_ambiguous = $false; identity_states_at_rejection = $null
        escape_observed = $null; field_status = 'not_tested'
        field_values = [ordered]@{third_party_item_selected=$null; application_menu_opened=$null; escape_restored_focus=$null}
        operator_confirmation = [ordered]@{correct_third_party_menu=$null; escape_key_used=$null; focus_restored=$null}
        awaiting_operator_confirmation = @('correct_third_party_menu','escape_key_used','focus_restored','third_party_menu_ownership')
        transitions = @(); cleanup_ok = $null; elapsed_ms = 0
        input_simulated = $false; menu_text_collected = $false; icon_names_collected = $false
        window_titles_collected = $false; privacy_paths_collected = $false
    }
}

function Get-TrayErrorCode($Record) {
    $allowed = @('local_file_required','alternate_stream_path','reparse_path','input_missing','input_too_large','invalid_sha256',
        'invalid_pid','invalid_seconds','same_process_roles','identical_inputs','input_hash_mismatch',
        'output_already_exists','output_in_tool_package','output_is_input','invalid_confirmation',
        'invalid_observation_report','observation_not_confirmable')
    $error = $Record.Exception
    while ($error) {
        if ($allowed -contains $error.Message) { return $error.Message }
        $error = $error.InnerException
    }
    return 'io_or_runtime_error'
}

function Open-TrayReport([string]$Path, [string[]]$Inputs) {
    $full = Assert-TrayLocalPath $Path $false
    $package = [IO.Path]::GetFullPath($PSScriptRoot).TrimEnd('\') + '\'
    if ($full.StartsWith($package, [StringComparison]::OrdinalIgnoreCase)) { Stop-TrayCheck 'output_in_tool_package' }
    foreach ($inputPath in $Inputs) {
        if ([string]::Equals($full, $inputPath, [StringComparison]::OrdinalIgnoreCase)) { Stop-TrayCheck 'output_is_input' }
    }
    if ([IO.File]::Exists($full) -or [IO.Directory]::Exists($full)) { Stop-TrayCheck 'output_already_exists' }
    return [IO.File]::Open($full, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
}

function Write-TrayReport($Stream, $Report) {
    $json = ConvertTo-Json -InputObject $Report -Depth 12 -Compress
    if ($Stream) {
        try {
            $bytes = [Text.UTF8Encoding]::new($false).GetBytes($json + "`n")
            $Stream.Write($bytes, 0, $bytes.Length)
            $Stream.Flush()
        } finally { $Stream.Dispose() }
    }
    [Console]::Out.WriteLine($json)
}
