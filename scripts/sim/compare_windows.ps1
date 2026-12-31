# SPDX-License-Identifier: LGPL-2.1-or-later
# compare_windows.ps1 - does InputCaps describe this PC's input devices as Windows' own tools do? A lab
# check, read only. Run in a signed-in desktop session (Raw Input lists nothing elsewhere):
#   powershell -ExecutionPolicy Bypass -File compare_windows.ps1 C:\path\inputcaps.exe
# Compared with:
#   Get-PnpDevice   ids, bus name, driver service and version, how the unit is attached, and that no
#                   keyboard, mouse or game controller is missing. Joined by container: InputCaps' device id
#                   holds the hash of it.
#   winmm           the game controller list that older games use (joyGetDevCaps), by vendor and product
#   XInput          how many of its slots hold a controller
# InputCaps asks neither Get-PnpDevice nor winmm; unlike it, this script has winmm read a pad's state. Prints no container and no serial. Exits 1 on a difference.
param([Parameter(Mandatory)][string]$Exe)
$ErrorActionPreference = 'Stop'
$script:failed = 0
function Check([bool]$ok, [string]$what) {
    if ($ok) { "ok    $what" } else { "FAIL  $what"; $script:failed++ }
}
function Value($v) { if ($v -and $v.state -eq 'known') { $v.value } }
function Hash([string]$text) {
    $h = [Security.Cryptography.SHA256]::Create().ComputeHash([Text.Encoding]::UTF8.GetBytes($text))
    (($h | ForEach-Object { $_.ToString('x2') }) -join '').Substring(0, 16)
}

[Console]::OutputEncoding = [Text.Encoding]::UTF8
$snap = (& $Exe probe --unbounded | Out-String) | ConvertFrom-Json
$devices = @($snap.devices | Where-Object { $_ })
"InputCaps lists $($devices.Count) device(s); Windows $([Environment]::OSVersion.Version)"

$null_container = '00000000-0000-0000-ffff-ffffffffffff'
$keys = 'DEVPKEY_Device_ContainerId', 'DEVPKEY_Device_BusReportedDeviceDesc', 'DEVPKEY_Device_Service', 'DEVPKEY_Device_DriverVersion', 'DEVPKEY_Device_HardwareIds'
$nodes = foreach ($p in Get-PnpDevice -PresentOnly | Where-Object InstanceId -Match '^(HID|USB|ACPI|BTHENUM|BTHLE|BTHLEDEVICE|ROOT|SWD|VMBUS|HIDI2C|PCI)\\') {
    $v = @{}
    foreach ($x in $p | Get-PnpDeviceProperty -KeyName $keys -ErrorAction SilentlyContinue) { if ($x.Type -ne 'Empty') { $v[$x.KeyName] = $x.Data } }
    $c = "$($v['DEVPKEY_Device_ContainerId'])".Trim('{}').ToLowerInvariant()
    $hw = @($v['DEVPKEY_Device_HardwareIds']) -join ';'
    $kind = if ($hw -match 'HID_DEVICE_UP:0001_U:0005') { 'gamepad' } elseif ($hw -match 'HID_DEVICE_UP:0001_U:0004') { 'joystick' }
        elseif ($p.Class -eq 'Keyboard') { 'keyboard' } elseif ($p.Class -eq 'Mouse') { 'mouse' }
    [pscustomobject]@{ Id = $p.InstanceId; Bus = ($p.InstanceId -split '\\')[0]; Kind = $kind; Null = ($c -eq $null_container -or -not $c)
        Hash = $(if ($c) { Hash $c }); Name = $v['DEVPKEY_Device_BusReportedDeviceDesc']; Service = $v['DEVPKEY_Device_Service']; Version = $v['DEVPKEY_Device_DriverVersion'] }
}

$buses = @{ usb = 'USB'; bluetooth = 'BTH'; platform = 'ACPI' }
foreach ($d in $devices) {
    $class = Value $d.class
    $label = "$($d.id -replace 'win-(unit-)?[0-9a-f]+', 'win-*') ($class)"
    $drv = Value $d.driver
    if ($d.id -match '^input:win-([0-9a-f]{16})/([0-9a-f]{4}):([0-9a-f]{4})') {
        $hash, $vid, $pid_ = $Matches[1], $Matches[2], $Matches[3]
        $own = @($nodes | Where-Object { $_.Hash -eq $hash })
        Check ($own.Count -gt 0) "${label}: Windows has this container ($($own.Count) nodes)"
        Check (@($own | Where-Object { $_.Id -match "VID_$vid&PID_$pid_" }).Count -gt 0) "${label}: vendor and product"
        $kinds = @(@($class) + @($d.other_classes | Where-Object { $_ }))
        $windows = @($own.Kind | Where-Object { $_ } | Sort-Object -Unique)
        Check ($windows.Count -gt 0 -and -not @($windows | Where-Object { $kinds -notcontains $_ }).Count) "${label}: kind (Windows: $($windows -join ', '))"
        $name = (Value $d.identity.name).plain
        if ($name) { Check (@($own.Name) -ccontains $name) "${label}: bus name" }
    } else {
        $own = @($nodes | Where-Object { $_.Null -and $_.Kind -eq $class })
        Check ($own.Count -gt 0) "${label}: Windows has such a part of the computer ($($own.Count))"
    }
    if ($drv) { Check (@($own | Where-Object { $_.Service -eq $drv.name -and $_.Version -eq $drv.version }).Count -gt 0) "${label}: driver $($drv.name) $($drv.version)" }
    $bus = $buses["$(Value $d.transport)"]
    if ($bus) { Check (@($own | Where-Object { $_.Bus -like "$bus*" }).Count -gt 0) "${label}: attached by $(Value $d.transport)" }
}
# The other way round: nothing that Windows calls a keyboard, mouse or game controller is missing.
foreach ($n in $nodes | Where-Object Kind) {
    $found = @(if ($n.Null) { $devices | Where-Object { $_.id -like 'input:win-unit-*' -and (Value $_.class) -eq $n.Kind } }
        else { $devices | Where-Object { $_.id -like "input:win-$($n.Hash)/*" } })
    Check ($found.Count -gt 0) "Windows' $($n.Kind) on $($n.Bus) ($($n.Service)) is listed"
}

Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Pads {
  // JOYCAPSW: only the ids at its start are read; the buffer is larger than the structure (728 bytes).
  [DllImport("winmm.dll")] static extern uint joyGetNumDevs();
  [DllImport("winmm.dll")] static extern uint joyGetDevCapsW(UIntPtr id, byte[] caps, uint size);
  [DllImport("winmm.dll")] static extern uint joyGetPosEx(uint id, int[] info);
  [DllImport("xinput1_4.dll")] static extern uint XInputGetCapabilities(uint slot, uint flags, byte[] caps);
  public static string[] Winmm() {
    var found = new System.Collections.Generic.List<string>();
    for (uint i = 0; i < joyGetNumDevs(); i++) {
      var c = new byte[728]; var pos = new int[13]; pos[0] = 52; pos[1] = 0xFF;
      if (joyGetDevCapsW((UIntPtr)i, c, 728) == 0 && joyGetPosEx(i, pos) == 0)
        found.Add(BitConverter.ToUInt16(c, 0).ToString("x4") + ":" + BitConverter.ToUInt16(c, 2).ToString("x4"));
    }
    found.Sort(StringComparer.Ordinal); return found.ToArray();
  }
  public static int Slots() { int n = 0; for (uint i = 0; i < 4; i++) if (XInputGetCapabilities(i, 0, new byte[20]) == 0) n++; return n; }
}
'@
$pads = @($devices | Where-Object { (Value $_.class) -in 'gamepad', 'joystick' })
$ours = @($pads | ForEach-Object { '{0:x4}:{1:x4}' -f (Value $_.identity.vendor), (Value $_.identity.product) } | Sort-Object)
$winmm = @([Pads]::Winmm())
Check (($ours -join ' ') -eq ($winmm -join ' ')) "game controllers: InputCaps [$($ours -join ' ')], winmm [$($winmm -join ' ')]"
$slots = [Pads]::Slots()
$xinput = @($pads | ForEach-Object { $_.paths } | Where-Object { $_.app_api -eq 'xinput' -and $_.reaches_app.state -eq 'read' }).Count
Check ($slots -eq $xinput) "XInput slots in use: $slots, InputCaps' XInput paths: $xinput"
if ($script:failed) { "compare: $($script:failed) difference(s)"; exit 1 }
'compare: Windows'' own tools agree'
