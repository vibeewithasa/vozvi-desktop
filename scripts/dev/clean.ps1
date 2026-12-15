# Removes regenerable build artifacts only. DRY RUN unless -Delete is given.
#   -Include "incremental,debug,release-intermediates,frontend"   (comma separated, one string; default: incremental,debug)
# Never touches: models, executables, source, .git, toolchain, dist-local, evidence, personal data.
# Never runs git clean or cargo clean. Refuses while a build or the app is running.
param(
    # One comma separated string: powershell -File cannot bind an array to a ValidateSet parameter.
    [string]$Include = 'incremental,debug',
    [switch]$Delete
)
$ErrorActionPreference = 'Stop'
$Repo = (Resolve-Path "$PSScriptRoot\..\..").Path
$Root = Split-Path $Repo -Parent
$Tauri = Join-Path $Repo 'src-tauri'

# The allow list: exact folders (relative to the project root) per category. Nothing else can be deleted.
$allowed = @{
    'incremental'           = @('gt\debug\incremental', 'gt\release\incremental', 'vozvi-desktop\src-tauri\target\debug\incremental', 'vozvi-desktop\src-tauri\target\release\incremental')
    'debug'                 = @('gt\debug', 'vozvi-desktop\src-tauri\target\debug')
    'release-intermediates' = @('gt\release\deps', 'gt\release\build', 'gt\release\.fingerprint', 'gt\release\examples', 'gt\release\wbuild',
                                'vozvi-desktop\src-tauri\target\release\deps', 'vozvi-desktop\src-tauri\target\release\build', 'vozvi-desktop\src-tauri\target\release\.fingerprint', 'vozvi-desktop\src-tauri\target\release\examples')
    'frontend'              = @('vozvi-desktop\dist')
}
# The lists are written for the main checkout folder; a worktree has another name.
$Name = Split-Path $Repo -Leaf
foreach ($key in @($allowed.Keys)) { $allowed[$key] = @($allowed[$key] | ForEach-Object { $_ -replace '^vozvi-desktop\\', "$Name\" }) }
$categories = @($Include -split '[,\s]+' | Where-Object { $_ })
$unknown = $categories | Where-Object { -not $allowed.ContainsKey($_) }
if ($unknown -or -not $categories) { throw "Unknown -Include category: $($unknown -join ', '). Allowed: $($allowed.Keys -join ', ')" }
# Anything under these is protected even if a rule above were wrong.
$protected = @('models', 'dist-local', 'toolchain', 'vozvi-api', 'backups', 'vozvi-desktop\.git', 'vozvi-desktop\src', 'vozvi-desktop\docs', 'vozvi-desktop\scripts', 'vozvi-desktop\node_modules') |
    ForEach-Object { Join-Path $Root ($_ -replace '^vozvi-desktop\\', "$Name\") }

function Test-HasReparsePoint([string]$Path) {
    if ((Get-Item -LiteralPath $Path -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { return $true }
    [bool](Get-ChildItem -LiteralPath $Path -Recurse -Force -Attributes ReparsePoint -ErrorAction SilentlyContinue | Select-Object -First 1)
}

$busy = Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.Name -match '^(cargo|rustc|link|cl|cmake|ninja|msbuild|vozvi-desktop.*)$' }
if ($busy) { Write-Warning ("Running: " + (($busy | ForEach-Object { "$($_.Name)#$($_.Id)" }) -join ', ')) }

$total = 0L
$selected = foreach ($category in $categories) {
    foreach ($relative in $allowed[$category]) {
        [pscustomobject]@{ Relative = $relative; Category = $category }
    }
}
$listed = @()
foreach ($entry in ($selected | Sort-Object { $_.Relative.Length })) {
    $path = [IO.Path]::GetFullPath((Join-Path $Root $entry.Relative))
    if (-not (Test-Path -LiteralPath $path)) { continue }
    if (-not $path.StartsWith($Root + '\', [StringComparison]::OrdinalIgnoreCase)) { Write-Warning "Skipped (outside root): $path"; continue }
    if ($protected | Where-Object { $path -eq $_ -or $path.StartsWith($_ + '\', [StringComparison]::OrdinalIgnoreCase) -or $_.StartsWith($path + '\', [StringComparison]::OrdinalIgnoreCase) }) { Write-Warning "Skipped (protected): $path"; continue }
    if ($listed | Where-Object { $path -eq $_ -or $path.StartsWith($_ + '\', [StringComparison]::OrdinalIgnoreCase) }) { continue }
    if (Test-HasReparsePoint $path) { Write-Warning "Skipped (junction or symlink inside): $path"; continue }
    $listed += $path
    $bytes = (Get-ChildItem -LiteralPath $path -Recurse -Force -File -ErrorAction SilentlyContinue | Measure-Object Length -Sum).Sum
    $total += [long]$bytes
    '{0,9:N1} MiB  {1}  [{2}]' -f ($bytes / 1MB), $path, $entry.Category
    if ($Delete) {
        if ($busy) { Write-Warning 'Not deleted: a build or the app is running.'; continue }
        Remove-Item -LiteralPath $path -Recurse -Force
    }
}
'{0,9:N3} GiB  {1}' -f ($total / 1GB), $(if ($Delete) { 'removed (or kept where skipped above)' } else { 'would be recovered (dry run; pass -Delete to remove)' })

# Evidence is reported, never deleted here. Keep the 5 newest runs, runs cited in docs and unique defect repros.
foreach ($folder in 'stt-corpus', 'personalization-validation', 'local-mvp') {
    $path = Join-Path $Tauri "target\$folder"
    if (Test-Path -LiteralPath $path) { '{0,9:N1} MiB  evidence kept: {1}' -f (((Get-ChildItem -LiteralPath $path -Recurse -Force -File -ErrorAction SilentlyContinue | Measure-Object Length -Sum).Sum) / 1MB), $path }
}
