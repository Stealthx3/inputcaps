# SPDX-License-Identifier: LGPL-2.1-or-later
# The examples (C, C++, Python, .NET) on Windows, built and run against the zip that
# scripts\package-windows.ps1 made, as an app maker would use it; and `inputcaps explain`.
# Run on Windows from the repository root, after that script. Needs Visual Studio's C++ tools, Python
# and the .NET SDK. Checks: every language prints the same lines for one capture, and gets a watch's
# first snapshot on the live system; explain names every device that a probe lists. Exits 1 if any fails.
$ErrorActionPreference = 'Stop'
$script:failed = 0
function Report([bool]$ok, [string]$what, $detail) {
    if ($ok) { Write-Output "ok    $what" } else {
        Write-Output "FAIL  $what"
        $detail | Select-Object -First 20 | ForEach-Object { Write-Output "      $_" }
        $script:failed++
    }
}
# Runs a command line in the work folder, both streams into one file; its exit code and lines. The C
# runtime and Python end lines with CR LF, .NET as the example says: Get-Content reads both the same.
function Run([string]$line) {
    Set-Content (Join-Path $work 'run.cmd') "@echo off`r`n$line" -Encoding ascii
    Push-Location $work
    try { & "$env:SystemRoot\System32\cmd.exe" /d /c 'run.cmd > run.txt 2>&1'; $code = $LASTEXITCODE } finally { Pop-Location }
    [pscustomobject]@{ Code = $code; Lines = @(Get-Content (Join-Path $work 'run.txt') -Encoding UTF8) }
}

$repo = (Get-Location).Path
$zip = @(Get-ChildItem target\package\*.zip)
if ($zip.Count -ne 1) { throw "one zip expected in target\package, found $($zip.Count)" }
$work = Join-Path $repo 'target\examples-gate'
if (Test-Path $work) { Remove-Item $work -Recurse -Force }
[void](New-Item -ItemType Directory $work)
Expand-Archive $zip[0].FullName (Join-Path $work 'zip')
# Everything goes into one folder, as the examples' build lines say.
Copy-Item (Join-Path $work 'zip\*\*') $work
Copy-Item examples\c\probe.c, examples\cpp\probe.cpp, examples\python\probe.py $work
Copy-Item examples\dotnet (Join-Path $work 'dotnet') -Recurse

$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$vcvars = & $vswhere -latest -products '*' -find 'VC\Auxiliary\Build\vcvars64.bat' | Select-Object -Last 1
$vc = "call `"$vcvars`" >nul || exit /b 1`r`n"
$b = Run ($vc + 'cl /nologo /W4 /WX /D_CRT_SECURE_NO_WARNINGS /std:c11 /I. /Fe:probe-c.exe probe.c inputcaps.lib')
Report ($b.Code -eq 0) 'C builds with MSVC against the zip (/W4 /WX)' $b.Lines
$b = Run ($vc + 'cl /nologo /W4 /WX /std:c++17 /EHsc /I. /Fe:probe-cpp.exe probe.cpp inputcaps.lib')
Report ($b.Code -eq 0) 'C++ builds with MSVC against the zip (/W4 /WX)' $b.Lines
$b = Run 'dotnet build dotnet\Probe.csproj -c Release -o dotnet-out --nologo -v q'
Report ($b.Code -eq 0) '.NET builds' $b.Lines
Copy-Item (Join-Path $work 'inputcaps.dll') (Join-Path $work 'dotnet-out')

# The SDK's own runtime may be newer than the one the example names.
$env:DOTNET_ROLL_FORWARD = 'Major'
$programs = [ordered]@{
    'C'      = 'probe-c.exe'
    'C++'    = 'probe-cpp.exe'
    'Python' = 'python probe.py'
    '.NET'   = 'dotnet dotnet-out\Probe.dll'
}

# One capture of this machine, replayed by each.
$c = Run "inputcaps.exe capture --out cap --label examples"
$tarball = $c.Lines | Select-Object -Last 1
$i = Run "inputcaps.exe import `"$tarball`" fixture"
Report ($c.Code -eq 0 -and $i.Code -eq 0) 'a capture to replay' ($c.Lines + $i.Lines)
$first = $null
foreach ($name in $programs.Keys) {
    $r = Run "$($programs[$name]) fixture"
    if ($null -eq $first) {
        $first = $r.Lines
        $good = $r.Code -eq 0 -and ($first -match '^devices \d+$') -and ($first -match '^report_bytes [1-9]')
        Report $good "$name replays the capture: $($first -match '^devices ')" $r.Lines
    } else {
        $same = ($r.Lines -join "`n") -ceq ($first -join "`n")
        Report ($r.Code -eq 0 -and $same) "$name prints the same $($first.Count) lines" $r.Lines
    }
}

# Live: a watch's first delivery is the starting snapshot. The C++ example has no watch.
$env:INC_EXAMPLE_WATCH_S = '4'
$live = [ordered]@{ 'C, waiting on the event' = 'probe-c.exe'; 'C, on the library''s thread' = "set INC_EXAMPLE_WATCH_MODE=thread`r`nprobe-c.exe" }
foreach ($name in 'Python', '.NET') { $live[$name] = $programs[$name] }
foreach ($name in $live.Keys) {
    $r = Run $live[$name]
    $seen = @($r.Lines -match '^watch generation ')
    Report ($r.Code -eq 0 -and $seen.Count -gt 0 -and $seen[0] -match 'initial yes$') "live watch, ${name}: $($seen | Select-Object -First 1)" $r.Lines
}
$r = Run $programs['C++']
Report ($r.Code -eq 0) 'live probe, C++' $r.Lines

$probe = Run 'inputcaps.exe probe'
$snap = ($probe.Lines -join "`n") | ConvertFrom-Json
$r = Run 'inputcaps.exe explain'
Write-Output ($r.Lines | ForEach-Object { "      $_" })
$missing = @($snap.devices | Where-Object { $r.Lines -notcontains "  id      $($_.id)" })
# An empty or missing list comes through as one $null, which counts as 1: leave it out.
$paths = @($snap.devices | ForEach-Object { $_.paths } | Where-Object { $_ }).Count
$shown = @($r.Lines -match '^  path ').Count
$end = "$(@($snap.devices).Count) device(s), $(@($snap.findings | Where-Object { $_ }).Count) finding(s)."
Report ($r.Code -eq 0 -and $missing.Count -eq 0 -and $shown -eq $paths -and $r.Lines[-1] -eq $end) "explain names every device and its $paths path(s): $($r.Lines[-1])" "expected: $end"

if ($script:failed) { Write-Output "examples: $($script:failed) check(s) failed"; exit 1 }
Write-Output 'examples: all checks passed'
