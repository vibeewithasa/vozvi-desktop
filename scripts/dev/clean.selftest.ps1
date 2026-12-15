# Exercises clean.ps1 against a throw-away copy of the folder layout. Touches nothing outside $env:TEMP.
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\dev\clean.selftest.ps1
$ErrorActionPreference = 'Stop'
$sandbox = Join-Path $env:TEMP ("vozvi-clean-selftest-" + [guid]::NewGuid().ToString('N').Substring(0, 8))
$failures = 0
function Check([string]$Name, [bool]$Condition) { if ($Condition) { "PASS  $Name" } else { "FAIL  $Name"; $script:failures++ } }
function Put([string]$Relative) { $p = Join-Path $sandbox $Relative; New-Item -ItemType Directory -Force (Split-Path $p) | Out-Null; Set-Content -LiteralPath $p -Value 'x' }
function Run([string]$CleanArgs) {
    $ErrorActionPreference = 'Continue'
    $script = Join-Path $sandbox 'vozvi-desktop\scripts\dev\clean.ps1'
    & powershell -NoProfile -ExecutionPolicy Bypass -Command "& '$script' $CleanArgs *>&1 | Out-String" 2>&1 | Out-String
}
try {
    New-Item -ItemType Directory -Force (Join-Path $sandbox 'vozvi-desktop\scripts\dev') | Out-Null
    Copy-Item (Join-Path $PSScriptRoot 'clean.ps1') (Join-Path $sandbox 'vozvi-desktop\scripts\dev\clean.ps1')
    foreach ($f in 'gt\debug\incremental\a.bin', 'gt\debug\deps\b.bin', 'gt\release\incremental\c.bin', 'gt\release\deps\d.bin', 'gt\release\vozvi-desktop.exe',
                   'dist-local\models\ggml-x.bin', 'dist-local\vozvi-desktop.exe', 'toolchain\keep.txt', 'vozvi-desktop\src\keep.ts', 'backups\keep.zip') { Put $f }

    $dry = Run ''
    Check 'dry run lists candidates' ($dry -match 'would be recovered')
    Check 'dry run deletes nothing' ((Test-Path "$sandbox\gt\debug\deps\b.bin") -and (Test-Path "$sandbox\gt\release\incremental\c.bin"))
    Check 'overlapping folders are counted once' ($dry -notmatch 'gt\\debug\\incremental\s+\[')

    $bad = Run '-Include nothing'
    Check 'unknown category is refused' ($bad -match 'Unknown -Include')
    Check 'unknown category deletes nothing' (Test-Path "$sandbox\gt\debug\deps\b.bin")

    Run '-Delete -Include incremental' | Out-Null
    Check 'incremental removed' (-not (Test-Path "$sandbox\gt\debug\incremental") -and -not (Test-Path "$sandbox\gt\release\incremental"))
    Check 'other build output kept' ((Test-Path "$sandbox\gt\debug\deps\b.bin") -and (Test-Path "$sandbox\gt\release\deps\d.bin"))

    Run '-Delete -Include "incremental,debug"' | Out-Null
    Check 'two categories in one string' (-not (Test-Path "$sandbox\gt\debug"))
    Check 'models, executables, toolchain, source and backups survive' ((Test-Path "$sandbox\dist-local\models\ggml-x.bin") -and (Test-Path "$sandbox\dist-local\vozvi-desktop.exe") -and
        (Test-Path "$sandbox\gt\release\vozvi-desktop.exe") -and (Test-Path "$sandbox\toolchain\keep.txt") -and (Test-Path "$sandbox\vozvi-desktop\src\keep.ts") -and (Test-Path "$sandbox\backups\keep.zip"))

    # A junction inside an allowed folder must stop the deletion and leave its target alone.
    New-Item -ItemType Junction -Path "$sandbox\gt\release\deps\link" -Target "$sandbox\toolchain" | Out-Null
    $junction = Run '-Delete -Include release-intermediates'
    Check 'junction is refused' ($junction -match 'junction or symlink')
    Check 'junction target and folder intact' ((Test-Path "$sandbox\toolchain\keep.txt") -and (Test-Path "$sandbox\gt\release\deps\d.bin"))
    (Get-Item "$sandbox\gt\release\deps\link").Delete()

    # A running application stops every deletion.
    Put 'gt\debug\deps\again.bin'
    $fake = Join-Path $sandbox 'vozvi-desktop-selftest.exe'
    Copy-Item "$env:WINDIR\System32\WindowsPowerShell\v1.0\powershell.exe" $fake
    $proc = Start-Process $fake -ArgumentList '-NoProfile', '-Command', 'Start-Sleep 60' -PassThru -WindowStyle Hidden
    try {
        Start-Sleep -Milliseconds 800
        $busy = Run '-Delete -Include debug'
        Check 'running process blocks deletion' (($busy -match 'Not deleted') -and (Test-Path "$sandbox\gt\debug\deps\again.bin"))
    } finally { Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue }
} finally {
    if (Test-Path $sandbox) {
        Get-ChildItem $sandbox -Recurse -Force -Attributes ReparsePoint -ErrorAction SilentlyContinue | ForEach-Object { $_.Delete() }
        Start-Sleep -Milliseconds 300
        Remove-Item -LiteralPath $sandbox -Recurse -Force -ErrorAction SilentlyContinue
    }
}
if ($failures) { "$failures check(s) failed"; exit 1 } else { 'all clean.ps1 checks passed' }
