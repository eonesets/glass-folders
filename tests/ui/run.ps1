# Кратко: запускает UI-сценарии без настоящей мыши. Делает временный «рабочий стол» и свои настройки,
# прогоняет каждый scenarios/*.gfs через glass-folders.exe (GF_SCRIPT), печатает PASS/FAIL. Картинки в tests/ui/out/<сценарий>/.
#
# Usage: powershell -File tests/ui/run.ps1 [name ...]   (no names = all scenarios)
# Needs: app/target/release/glass-folders.exe (cargo build --release --features testing in app/), or env GF_EXE = other build.
# Safe while the user works: windows invisible + click-through, no focus steal, real cursor never touched,
# demo desktop in %TEMP% (real Desktop and real settings untouched), autostart in a test registry key.
# Scenario lines '#fixture big' (+ folder Big, 60 items), '#fixture extdrop' (+ loose desktop files),
# '#fixture bottom-tile' (places Games 2x2 tile near bottom of physical work area),
# '#fixture v12-img' (+ valid opaque Work\pic.png 160x120 & Work\pic2.png 120x160), '#fixture v12-seed' (seeds
# widgets.json with note-seed, note-collapsed, photo-seed + .md/200x150 PNG in test APPDATA and pins Games).

param([Parameter(ValueFromRemainingArguments = $true)][string[]]$Names)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$exe = if ($env:GF_EXE) { Resolve-Path $env:GF_EXE } else { Join-Path $root '..\..\app\target\release\glass-folders.exe' | Resolve-Path }
$outAll = Join-Path $root 'out'

# Safety: the exe must be built with --features testing. Otherwise GF_SCRIPT is ignored and the app would
# open on the user's REAL desktop and hide real folder icons instead of running headless against a demo desktop.
$exeText = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($exe))
if (-not $exeText.Contains('glass-folders-testing-hooks')) {
    [Console]::Error.WriteLine(("{0} was built without the 'testing' feature. Build it with:`n  cd app; cargo build --release --features testing" -f $exe))
    exit 2
}
$exeText = $null
$scen = Get-ChildItem (Join-Path $root 'scenarios') -Filter *.gfs | Where-Object { -not $Names -or $Names -contains $_.BaseName }

# Physical work area (same coordinates as win::work_area() in DPI-aware glass-folders.exe).
if (-not ('GfWinArea' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class GfWinArea {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] static extern bool SetProcessDpiAwarenessContext(IntPtr ctx);
    [DllImport("user32.dll")] static extern bool SystemParametersInfoW(uint a, uint b, out RECT r, uint f);
    [DllImport("user32.dll")] static extern uint GetDpiForSystem();
    public static int[] Get() {
        try { SetProcessDpiAwarenessContext(new IntPtr(-4)); } catch {}
        RECT r;
        SystemParametersInfoW(0x0030, 0, out r, 0);
        uint dpi = 96;
        try { dpi = GetDpiForSystem(); } catch {}
        return new int[] { r.Left, r.Top, r.Right, r.Bottom, (int)dpi };
    }
}
'@
}

# Real user Run\GlassFolders snapshot + restore guard: tests must NEVER mutate the user's real autostart key.
$realRunKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
function Get-RealAutostart {
    try {
        $p = Get-ItemProperty -Path $realRunKey -Name 'GlassFolders' -ErrorAction Stop
        return @{ Exists = $true; Value = [string]$p.GlassFolders }
    } catch {
        return @{ Exists = $false; Value = $null }
    }
}
function Restore-RealAutostart($snap) {
    if ($snap.Exists) {
        Set-ItemProperty -Path $realRunKey -Name 'GlassFolders' -Value $snap.Value -Type String
    } else {
        Remove-ItemProperty -Path $realRunKey -Name 'GlassFolders' -ErrorAction SilentlyContinue
    }
}

# Fresh demo desktop: folder Work = groups Docs, Tools + loose files (Misc group).
function New-Fixture($dir) {
    if (Test-Path $dir) { Remove-Item $dir -Recurse -Force }
    $w = Join-Path $dir 'Work'
    foreach ($d in 'Docs', 'Tools') { New-Item -ItemType Directory -Force (Join-Path $w $d) | Out-Null }
    # items = shortcut types only (model::is_item); .bat that do nothing, in case one is ever launched
    foreach ($f in 'Docs\alpha.bat', 'Docs\beta.bat', 'Tools\gamma.bat', 'notes.bat') { 'rem test' | Set-Content (Join-Path $w $f) }
    # second folder: drop target for shortcuts dragged out of Work
    $m = Join-Path $dir 'Games'
    New-Item -ItemType Directory -Force $m | Out-Null
    'rem test' | Set-Content (Join-Path $m 'chess.bat')
}

# Writes a guaranteed-valid opaque 32-bit ARGB PNG of size $w x $h using .NET System.Drawing.Bitmap.
function Write-SolidPng($path, [int]$w, [int]$h, [int]$r, [int]$g, [int]$b) {
    Add-Type -AssemblyName System.Drawing
    $bmp = New-Object System.Drawing.Bitmap($w, $h, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    try {
        $gfx = [System.Drawing.Graphics]::FromImage($bmp)
        try {
            $gfx.Clear([System.Drawing.Color]::FromArgb(255, $r, $g, $b))
        } finally {
            $gfx.Dispose()
        }
        $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    } finally {
        $bmp.Dispose()
    }
}

# Optional fixture parts, by '#fixture NAME' lines in the scenario.
function Add-Fixture($dir, $names) {
    if ($names -contains 'big') {
        # Big = 3 groups x 15 + 15 loose = 60 items
        $b = Join-Path $dir 'Big'
        foreach ($gi in 1..3) {
            $gd = Join-Path $b "Group$gi"
            New-Item -ItemType Directory -Force $gd | Out-Null
            foreach ($i in 1..15) { 'rem test' | Set-Content (Join-Path $gd ('g{0}item{1:D2}.bat' -f $gi, $i)) }
        }
        foreach ($i in 1..15) { 'rem test' | Set-Content (Join-Path $b ('loose{0:D2}.bat' -f $i)) }
    }
    if ($names -contains 'demo14') {
        # Demo = 4 groups (4+3+4) + 3 loose = 14 items, one box, first group saved 1x1 at x1 (user's report)
        $dm = Join-Path $dir 'Demo'
        foreach ($gd in 'Apps','Games','Work') { New-Item -ItemType Directory -Force (Join-Path $dm $gd) | Out-Null }
        $n = 0
        foreach ($gd in 'Apps','Games','Work') {
            $cnt = if ($gd -eq 'Games') { 3 } else { 4 }
            foreach ($i in 1..$cnt) { $n++; 'rem test' | Set-Content (Join-Path $dm ("$gd\i{0:D2}.bat" -f $n)) }
        }
        foreach ($i in 1..3) { $n++; 'rem test' | Set-Content (Join-Path $dm ("loose{0:D2}.bat" -f $i)) }
        $cfg = '{"color":null,"cols":null,"order":[],"groups":{"Apps":{"w":1,"h":1,"color":"#10893e","x":1,"y":0},"Games":{"w":2,"h":2,"color":"#10893e","x":2,"y":0},"Work":{"color":"#10893e","x":0,"y":5}},"plates":1}'
        Set-Content -Path (Join-Path $dm '.glassfolder.json') -Value $cfg -Encoding ASCII
    }
    if ($names -contains 'extdrop') {
        # loose desktop files = things dragged in from outside
        foreach ($f in 'loose.bat', 'copyme.bat', 'note.txt') { 'rem test' | Set-Content (Join-Path $dir $f) }
    }
    if ($names -contains 'bottom-tile') {
        # Place small 2x2 Games tile near the bottom edge of work_area so opening the 802+px Settings page
        # overflows below work_area unless fit_panel clamps it back inside the screen.
        $wa = [GfWinArea]::Get()
        $scale = [double]$wa[4] / 96.0
        $tx = $wa[0] + [int][Math]::Round(200 * $scale)
        $ty = $wa[3] - [int][Math]::Round(130 * $scale)
        $tw = [int][Math]::Round(108 * $scale)
        $th = [int][Math]::Round(114 * $scale)
        $cfgPath = Join-Path (Join-Path $dir 'Games') '.glassfolder.json'
        "{`"tile`":[$tx,$ty,$tw,$th]}" | Set-Content -Path $cfgPath -Encoding ASCII
    }
    if ($names -contains 'v12-img') {
        # Valid opaque 160x120 PNG (4:3, Work\pic.png) and 120x160 PNG (3:4, Work\pic2.png) for photo picker and extdrop tests.
        Write-SolidPng (Join-Path $dir 'Work\pic.png') 160 120 40 120 220
        Write-SolidPng (Join-Path $dir 'Work\pic2.png') 120 160 220 90 40
    }
}

# Pre-seeded isolated APPDATA + pinned Games state for '#fixture v12-seed' (restart restore & X-delete tests).
function Add-SeedFixture($desk, $cfg) {
    $wa = [GfWinArea]::Get()
    $scale = [double]$wa[4] / 96.0
    $wDir = Join-Path $cfg 'widgets'
    $mDir = Join-Path $wDir 'media'
    New-Item -ItemType Directory -Force $mDir | Out-Null

    $utf8NoBom = New-Object System.Text.UTF8Encoding $false
    $md = "# Seeded Note`n`n- [ ] milk`n`n| A | B |`n|---|---|`n| 1 | 2 |`n"
    [System.IO.File]::WriteAllText((Join-Path $wDir 'note-seed.md'), $md, $utf8NoBom)
    $mdCollapsed = "# Collapsed Note`n`nRestored collapsed on startup.`n"
    [System.IO.File]::WriteAllText((Join-Path $wDir 'note-collapsed.md'), $mdCollapsed, $utf8NoBom)

    # Valid opaque 200x150 PNG (aspect 4:3 = 1.3333334 matching seeded 200x150 photo rect)
    Write-SolidPng (Join-Path $mDir 'photo-seed.png') 200 150 40 160 100

    # Physical rects scaled by system DPI so logical sizes are exact 280x220 (notes) and 200x150 (photo) at any DPI.
    $nx = $wa[0] + [int][Math]::Round(100 * $scale)
    $ny = $wa[1] + [int][Math]::Round(100 * $scale)
    $nw = [int][Math]::Round(280 * $scale)
    $nh = [int][Math]::Round(220 * $scale)
    $cx = $wa[0] + [int][Math]::Round(100 * $scale)
    $cy = $wa[1] + [int][Math]::Round(350 * $scale)
    $cw = [int][Math]::Round(280 * $scale)
    $ch = [int][Math]::Round(220 * $scale)
    $px = $wa[0] + [int][Math]::Round(420 * $scale)
    $py = $wa[1] + [int][Math]::Round(100 * $scale)
    $pw = [int][Math]::Round(200 * $scale)
    $ph = [int][Math]::Round(150 * $scale)

    $widgetsJson = @"
{
  "version": 1,
  "widgets": [
    {
      "id": "note-seed",
      "kind": { "type": "note", "md_file": "note-seed.md", "color": null },
      "rect": [$nx, $ny, $nw, $nh],
      "pinned": true,
      "collapsed": false,
      "z": 1,
      "created_at": 1700000000
    },
    {
      "id": "note-collapsed",
      "kind": { "type": "note", "md_file": "note-collapsed.md", "color": "#10893e" },
      "rect": [$cx, $cy, $cw, $ch],
      "pinned": true,
      "collapsed": true,
      "z": 2,
      "created_at": 1700000001
    },
    {
      "id": "photo-seed",
      "kind": { "type": "photo", "image_file": "photo-seed.png", "aspect": 1.3333334 },
      "rect": [$px, $py, $pw, $ph],
      "pinned": true,
      "collapsed": false,
      "z": 3,
      "created_at": 1700000002
    }
  ],
  "edges": []
}
"@
    [System.IO.File]::WriteAllText((Join-Path $cfg 'widgets.json'), $widgetsJson, $utf8NoBom)

    $gx = $wa[0] + [int][Math]::Round(200 * $scale)
    $gy = $wa[1] + [int][Math]::Round(200 * $scale)
    $gamesCfg = Join-Path (Join-Path $desk 'Games') '.glassfolder.json'
    "{`"pin`":[$gx,$gy]}" | Set-Content -Path $gamesCfg -Encoding ASCII
}

# Autostart test key (HKCU\<key>): never the real Run key.
function Remove-TestKey($key) {
    try { Remove-Item "HKCU:\$key" -Recurse -Force -ErrorAction Stop } catch {}
    $parent = 'HKCU:\Software\GlassFoldersUiTest'
    try {
        if ((Test-Path $parent) -and -not (Get-ChildItem $parent -ErrorAction Stop) -and -not (Get-Item $parent).Property) {
            Remove-Item $parent -Force -ErrorAction Stop
        }
    } catch {}
}

$fail = 0
foreach ($s in $scen) {
    $realSnap = Get-RealAutostart
    $tmp = Join-Path $env:TEMP "gf-test\$($s.BaseName)"
    New-Fixture (Join-Path $tmp 'desk')
    $fix = @(Get-Content $s.FullName -Encoding UTF8 | Where-Object { $_ -like '#fixture *' } | ForEach-Object { $_.Substring(9).Trim() })
    Add-Fixture (Join-Path $tmp 'desk') $fix
    $regKey = "Software\GlassFoldersUiTest\$($s.BaseName)"
    Remove-TestKey $regKey
    $cfg = Join-Path $tmp 'appdata\glass-folders'
    if (Test-Path $cfg) { Remove-Item $cfg -Recurse -Force }
    New-Item -ItemType Directory -Force $cfg | Out-Null
    if ($fix -contains 'v12-seed') { Add-SeedFixture (Join-Path $tmp 'desk') $cfg }
    # fixed settings: Persian UI, rest default (same pictures on any PC). Scenario line '#settings {json}' overrides.
    $set = (Get-Content $s.FullName -Encoding UTF8 | Where-Object { $_ -like '#settings *' } | Select-Object -First 1)
    $set = if ($set) { $set.Substring(10) } else { '{"lang":0}' }
    $set | Set-Content (Join-Path $cfg 'settings.json')
    $out = Join-Path $outAll $s.BaseName
    if (Test-Path $out) { Remove-Item $out -Recurse -Force }

    $psi = New-Object System.Diagnostics.ProcessStartInfo $exe
    $psi.UseShellExecute = $false
    $psi.EnvironmentVariables['GF_SCRIPT'] = $s.FullName
    $psi.EnvironmentVariables['GF_OUT'] = $out
    $psi.EnvironmentVariables['GF_DESKTOP'] = Join-Path $tmp 'desk'
    $psi.EnvironmentVariables['APPDATA'] = Join-Path $tmp 'appdata'
    $psi.EnvironmentVariables['GF_STAY'] = '1'
    $psi.EnvironmentVariables['GF_AUTOSTART_KEY'] = $regKey
    $p = [System.Diagnostics.Process]::Start($psi)
    if (-not $p.WaitForExit(90000)) { $p.Kill(); $code = 2 } else { $code = $p.ExitCode }
    Remove-TestKey $regKey
    $realAfter = Get-RealAutostart
    if ($realSnap.Exists -ne $realAfter.Exists -or $realSnap.Value -ne $realAfter.Value) {
        Restore-RealAutostart $realSnap
        Write-Output ("ERROR {0}: real HKCU Run\GlassFolders was mutated! Restored snapshot." -f $s.BaseName)
        $code = 3
    }
    $res = if ($code -eq 0) { 'PASS' } else { 'FAIL'; $fail++ }
    Write-Output ("{0,-5} {1}  (exit {2}, log {3})" -f $res, $s.BaseName, $code, (Join-Path $out 'log.txt'))
    if ($code -ne 0 -and (Test-Path (Join-Path $out 'log.txt'))) { Get-Content (Join-Path $out 'log.txt') -Tail 5 }
}
exit $fail
