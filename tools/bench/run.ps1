# One-shot performance report for Windows: system info + sim stress + GPU frame cost + rollback soak.
# Writes bench_report_<timestamp>.txt next to this script; send that file back.
#
#   run.bat            full run (about 3-5 minutes)
#   run.ps1 -Quick     tiny counts, just to check the script works
#
# Works from a prebuilt bundle (stackshot.exe, stress.exe, soak.exe next to this script) or from a
# repo checkout (builds with cargo on first use).
param([switch]$Quick)
$ErrorActionPreference = 'Continue'
Set-Location -Path $PSScriptRoot
$here = $PSScriptRoot

if (Test-Path (Join-Path $here 'stackshot.exe')) {
    $bin = $here; $exbin = $here
} else {
    $root = (Resolve-Path (Join-Path $here '..\..')).Path
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        Write-Host 'No prebuilt binaries here and cargo is not installed. Use the bundle or install Rust (https://rustup.rs).'
        exit 1
    }
    Write-Host 'Building (release). First time takes several minutes...'
    Push-Location $root
    cargo build --release -p stackshot
    cargo build --release -p ss_sim --example stress
    cargo build --release -p ss_net --example soak
    Pop-Location
    $bin = Join-Path $root 'target\release'
    $exbin = Join-Path $root 'target\release\examples'
}

$out = Join-Path $here ("bench_report_{0}.txt" -f (Get-Date -Format 'yyyyMMdd_HHmmss'))
# Relative path (the script runs from its own folder) so the report never contains the user's profile path.
$tmp = 'bench_tmp'
New-Item -ItemType Directory -Path $tmp -Force | Out-Null

function Log([string]$s) { Write-Host $s; $s | Out-File -FilePath $out -Append -Encoding utf8 }
function Section([string]$s) { Log ''; Log "=================== $s" }
function Run([string]$exe, [string[]]$a) {
    Log ('$ ' + (Split-Path $exe -Leaf) + ' ' + ($a -join ' '))
    if (-not (Test-Path $exe)) { Log "(missing: $exe)"; return }
    & $exe @a 2>&1 | ForEach-Object { Log ("$_") }
    Log "(exit $LASTEXITCODE)"
}

'' | Out-File -FilePath $out -Encoding utf8
Section 'SYSTEM'
$cpu = Get-CimInstance Win32_Processor | Select-Object -First 1
$gpus = Get-CimInstance Win32_VideoController
$mem = (Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory
Log ("date: " + (Get-Date).ToUniversalTime().ToString('o'))
Log ("os: " + (Get-CimInstance Win32_OperatingSystem).Caption)
Log ("cpu: " + $cpu.Name + " (" + $cpu.NumberOfCores + " cores / " + $cpu.NumberOfLogicalProcessors + " threads)")
Log ("ram: {0:N1} GB" -f ($mem / 1GB))
foreach ($g in $gpus) { Log ("gpu: " + $g.Name + " driver " + $g.DriverVersion) }
Log ("power plan: " + ((powercfg /getactivescheme) -join ' '))
try { $b = Get-CimInstance Win32_Battery; if ($b) { Log 'laptop (battery present): plug in the charger and close other apps for best results' } } catch {}

if ($Quick) { $bullets = @('2000'); $part = '20000'; $sz = '640x360'; $soakSecs = '3' }
else { $bullets = @('10000','50000','250000'); $part = '1000000'; $sz = '1920x1080'; $soakSecs = '15' }

$exe = if (Test-Path (Join-Path $bin 'stackshot.exe')) { Join-Path $bin 'stackshot.exe' } else { Join-Path $bin 'stackshot' }

Section 'SIM STRESS (ms per tick; budget 8.33 ms at 120 Hz)'
Run (Join-Path $exbin 'stress.exe') $bullets

Section "GPU FRAME COST, 50k bullets + particle flood, headless ($sz)"
foreach ($q in 'low','high','insane') {
    Run $exe @('--mute','--no-steam','--no-mods','--shot',(Join-Path $tmp "$q.png"),'--stress','50000','--particles',$part,'--quality',$q,'--size',$sz,'--ticks','600','--shot-frames','24')
}

Section "GPU FRAME COST on the low-power GPU (integrated, if the PC has one; same adapter otherwise) ($sz)"
foreach ($q in 'low','high') {
    Run $exe @('--mute','--no-steam','--no-mods','--adapter','low-power','--shot',(Join-Path $tmp "lp_$q.png"),'--stress','50000','--particles',$part,'--quality',$q,'--size',$sz,'--ticks','600','--shot-frames','24')
}

Section "GPU FRAME COST, plain 2-player scene, headless ($sz)"
Run $exe @('--mute','--no-steam','--no-mods','--shot',(Join-Path $tmp 'duel.png'),'--quality','high','--size',$sz,'--ticks','600','--shot-frames','24')

Section 'ROLLBACK SOAK (per-peer update ms; budget 8.33 ms)'
Run (Join-Path $exbin 'soak.exe') @('10000','60','0.05',$soakSecs,'2')
Run (Join-Path $exbin 'soak.exe') @('50000','60','0.05',$soakSecs,'2')
if (-not $Quick) { Run (Join-Path $exbin 'soak.exe') @('20000','60','0.05',$soakSecs,'2','16') }

Section 'DONE'
Log ("Report written to: " + (Split-Path $out -Leaf) + " (in the same folder as run.bat)")
Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
