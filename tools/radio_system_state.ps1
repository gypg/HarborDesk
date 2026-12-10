# Independent Windows inventory for a field test. Emit only service states and counts.
$ErrorActionPreference = 'Stop'
function Service-State([string]$Name) {
    $service = Get-Service -Name $Name -ErrorAction SilentlyContinue
    if ($null -eq $service) { return 'unavailable' }
    return $service.Status.ToString()
}
$wifi = @(Get-CimInstance -Namespace root/StandardCimv2 -ClassName MSFT_NetAdapter -Property NdisPhysicalMedium -ErrorAction Stop |
    Where-Object { $_.NdisPhysicalMedium -in 1,9 })
$bluetooth = @(Get-CimInstance -ClassName Win32_PnPEntity -Filter "PNPClass = 'Bluetooth'" -Property Present -ErrorAction Stop |
    Where-Object { $_.Present -eq $true })
[ordered]@{
    wlan_service = Service-State 'WlanSvc'
    bluetooth_service = Service-State 'bthserv'
    wlan_media_adapters = $wifi.Count
    present_bluetooth_class_nodes = $bluetooth.Count
} | ConvertTo-Json -Compress
