# SPDX-License-Identifier: LGPL-2.1-or-later
# Puts a Windows build into one zip and checks it as a user would meet it. Run on Windows, from the
# repository root, after these two (one command each: inputcaps.exe and inputcaps.dll share a name,
# and one command linking both can collide on inputcaps.pdb):
#   cargo build --release --locked -p inputcaps-ffi
#   cargo build --release --locked -p inputcaps-cli
#   powershell -ExecutionPolicy Bypass -File scripts\package-windows.ps1
# Checks: the exe and the DLL import nothing that isn't part of Windows; the exe, alone in an empty
# folder and with only Windows on PATH, works from Command Prompt and from PowerShell; the DLL
# answers through its C interface; the zip unpacks again. Exits 1 if any check fails.
# Output: target\package\<name>.zip and <name>.zip.sha256. A build that isn't a release says -dev.
param([switch]$Release)
$ErrorActionPreference = 'Stop'
$script:failed = 0
function Report([bool]$ok, [string]$what, $detail) {
    if ($ok) { Write-Output "ok    $what" } else {
        Write-Output "FAIL  $what"
        $detail | Select-Object -First 15 | ForEach-Object { Write-Output "      $_" }
        $script:failed++
    }
}

$built = Join-Path (Get-Location) 'target\release'
$work = Join-Path (Get-Location) 'target\package'
if (Test-Path $work) { Remove-Item $work -Recurse -Force }
$versionLine = & "$built\inputcaps.exe" --version
if ($versionLine -notmatch '^inputcaps (\S+) \(snapshot schema (\S+)\)$') { throw "unexpected version line: $versionLine" }
$version, $schema = $Matches[1], $Matches[2]
# A version that already names a pre-release (1.2.0-dev) isn't marked twice.
$name = if ($Release -or $version -match '-') { "inputcaps-$version-windows-x86_64" } else { "inputcaps-$version-dev-windows-x86_64" }
$folder = New-Item -ItemType Directory -Force (Join-Path $work $name)

# Flat: everything a terminal user needs is next to the exe.
$contents = [ordered]@{
    "$built\inputcaps.exe"                          = 'inputcaps.exe'
    "$built\inputcaps.dll"                          = 'inputcaps.dll'
    "$built\inputcaps.dll.lib"                      = 'inputcaps.lib'
    'include\inputcaps.h'                           = 'inputcaps.h'
    'schema\inputcaps-snapshot-v1.schema.json'      = 'inputcaps-snapshot-v1.schema.json'
    'docs\WINDOWS.md'                               = 'WINDOWS.md'
    'docs\CHANGELOG.md'                             = 'CHANGELOG.md'
    'LICENSE'                                       = 'LICENSE.txt'
    'NOTICE'                                        = 'NOTICE.txt'
}
foreach ($from in $contents.Keys) { Copy-Item $from (Join-Path $folder $contents[$from]) }

# Imports. The C runtime must be inside the binaries (.cargo/config.toml).
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$dumpbin = & $vswhere -latest -products '*' -find '**\Hostx64\x64\dumpbin.exe' | Select-Object -Last 1
$system = Join-Path $env:SystemRoot 'System32'
foreach ($binary in 'inputcaps.exe', 'inputcaps.dll') {
    $imports = & $dumpbin /nologo /dependents (Join-Path $folder $binary) 2>&1 |
        ForEach-Object { "$_".Trim() } | Where-Object { $_ -like '*.dll' -and $_ -notmatch '\s' } | Sort-Object -Unique
    $foreign = @($imports | Where-Object {
        $_ -match '^(vcruntime|msvcp|msvcr|ucrtbase|api-ms-win-crt)' -or
        ($_ -notlike 'api-ms-win-*' -and -not (Test-Path (Join-Path $system $_)))
    })
    Report ($imports.Count -gt 0 -and $foreign.Count -eq 0) "$binary imports only Windows: $($imports -join ' ')" $foreign
}

# The exe on its own.
$alone = New-Item -ItemType Directory -Force (Join-Path $work 'alone')
Copy-Item (Join-Path $folder 'inputcaps.exe') $alone
$path = $env:PATH
$env:PATH = "$system;$env:SystemRoot"
Push-Location $alone
try {
    $shells = [ordered]@{
        'Command Prompt' = { param($c) & "$system\cmd.exe" /d /c "inputcaps.exe $c" 2>&1 }
        'PowerShell'     = { param($c) & "$system\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -Command ".\inputcaps.exe $c; exit `$LASTEXITCODE" 2>&1 }
    }
    foreach ($shell in $shells.Keys) {
        foreach ($command in 'probe', 'windows-facts') {
            $text = (& $shells[$shell] $command) -join "`n"
            $exit = $LASTEXITCODE
            $json = $null
            try { $json = $text | ConvertFrom-Json } catch { }
            if ($command -eq 'probe') {
                $good = $exit -eq 0 -and $json.schema_version -eq $schema -and $json.environment.os.value.id -eq 'windows'
                $says = "Windows build $($json.environment.os.value.version_id)"
            } else {
                $good = $exit -eq 0 -and $json.raw_input -and $json.xinput -and $json.gaming_input -and $json.gameinput
                # A count only for a list that was read: an unavailable source has none.
                $raw = if ($json.raw_input.status -eq 'read') { "read ($(@($json.raw_input.facts.devices).Count) devices)" } else { $json.raw_input.status }
                $says = "raw_input=$raw, xinput=$($json.xinput.status), " +
                    "gaming_input=$($json.gaming_input.status) $($json.gaming_input.detail), gameinput inbox=$($json.gameinput.facts.inbox_runtime)"
            }
            Report $good "alone from ${shell}: $command -> $says" ($text -split "`n")
        }
    }
} finally {
    Pop-Location
    $env:PATH = $path
}

# The DLL through its C interface.
$dll = (Join-Path $folder 'inputcaps.dll').Replace('\', '\\')
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class Inc {
    [DllImport("$dll")] static extern IntPtr inc_schema_version();
    [DllImport("$dll")] static extern IntPtr inc_context_new();
    [DllImport("$dll")] static extern void inc_context_free(IntPtr c);
    [DllImport("$dll")] static extern IntPtr inc_probe(IntPtr c, IntPtr scope, IntPtr options);
    [DllImport("$dll")] static extern IntPtr inc_snapshot_json(IntPtr s);
    [DllImport("$dll")] static extern void inc_snapshot_free(IntPtr s);
    [DllImport("$dll")] static extern void inc_string_free(IntPtr s);
    [DllImport("kernel32", CharSet = CharSet.Unicode)] static extern IntPtr GetModuleHandleW(string name);
    [DllImport("kernel32")] static extern bool FreeLibrary(IntPtr module);
    // Gives back every use of the library; true if it stays loaded all the same.
    public static bool StaysLoaded() {
        for (int i = 0; i < 50; i++) {
            IntPtr m = GetModuleHandleW("$dll");
            if (m == IntPtr.Zero) return false;
            FreeLibrary(m);
        }
        return GetModuleHandleW("$dll") != IntPtr.Zero;
    }
    public static string Schema() { return Marshal.PtrToStringAnsi(inc_schema_version()); }
    public static string Probe() {
        IntPtr c = inc_context_new(), s = inc_probe(c, IntPtr.Zero, IntPtr.Zero), j = inc_snapshot_json(s);
        string r = Marshal.PtrToStringAnsi(j);
        inc_string_free(j); inc_snapshot_free(s); inc_context_free(c);
        return r;
    }
}
"@
$probed = [Inc]::Probe() | ConvertFrom-Json
Report ([Inc]::Schema() -eq $schema -and $probed.schema_version -eq $schema) "inputcaps.dll: schema $([Inc]::Schema()), one probe through the C interface" @()
# Last use of the DLL here: its threads may still run when an app unloads it, so it must stay.
Report ([Inc]::StaysLoaded()) 'inputcaps.dll stays loaded after a probe, however often it is unloaded' @()

# The zip, made by Windows' own tar, and read back.
$zip = Join-Path $work "$name.zip"
& "$system\tar.exe" -a -c -f $zip -C $work $name
$expected = $contents.Values | ForEach-Object { "$name/$_" } | Sort-Object
$inside = & "$system\tar.exe" -t -f $zip | Where-Object { $_ -notlike '*/' } | Sort-Object
Report (-not (Compare-Object $expected $inside)) "zip holds $(@($inside).Count) files under $name/" $inside
$sum = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
[IO.File]::WriteAllText("$zip.sha256", "$sum  $name.zip`n")
Remove-Item $alone -Recurse -Force
Write-Output "$sum  $name.zip"
if ($script:failed) { Write-Output "package: $($script:failed) check(s) failed"; exit 1 }
Write-Output 'package: all checks passed'
