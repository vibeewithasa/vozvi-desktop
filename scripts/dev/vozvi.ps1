# Development tasks for Windows PowerShell 5.1+. Paths are derived from this file's location:
#   <root>\vozvi-desktop (source) \gt (build output) \toolchain \dist-local (apps + models)
# Usage: powershell -NoProfile -ExecutionPolicy Bypass -File scripts\dev\vozvi.ps1 <command> [options]
#   storage                        sizes per area, warnings against the storage budget
#   models                         verify the shared models folder against scripts\dev\models.json (never downloads)
#   build   -Variant cpu|vulkan    release build into <root>\gt (add -Publish to copy the exe to dist-local)
#   publish -Variant cpu|vulkan    copy the built exe to dist-local, keeping the previous one
#   cargo [-Variant v] -CargoArgs "<args>"      run cargo with the project's build environment (shared target dir, libclang, cmake)
#   validate [-Vulkan]             lint, typecheck, tests, build check, cargo fmt/check/clippy/test (and the Vulkan check/clippy/test)
#   rollback [-Name <file>] [-Remove]   run an older executable from dist-local\previous: hard-links the models beside it (no copies); -Remove undoes it
param(
    [Parameter(Mandatory, Position = 0)][ValidateSet('storage', 'models', 'build', 'publish', 'validate', 'cargo', 'rollback')][string]$Command,
    [ValidateSet('cpu', 'vulkan')][string]$Variant = 'cpu',
    [switch]$Publish,
    [switch]$Vulkan,
    [string]$CargoArgs,
    [string]$Name,
    [switch]$Remove
)
$ErrorActionPreference = 'Stop'
$Repo = (Resolve-Path "$PSScriptRoot\..\..").Path
$Root = Split-Path $Repo -Parent
$Gt = Join-Path $Root 'gt'
$Toolchain = Join-Path $Root 'toolchain'
$Dist = Join-Path $Root 'dist-local'
$Models = Join-Path $Dist 'models'
$GiB = 1GB

function Get-Bytes([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) { return 0 }
    $sum = (Get-ChildItem -LiteralPath $Path -Recurse -Force -File -ErrorAction SilentlyContinue | Measure-Object Length -Sum).Sum
    if ($sum) { $sum } else { 0 }
}

function Use-BuildEnvironment([string]$Which) {
    $env:CARGO_TARGET_DIR = $Gt
    # whisper.cpp's CMake build starts MSBuild worker nodes that otherwise idle for minutes and make clean.ps1 refuse.
    $env:MSBUILDDISABLENODEREUSE = '1'
    # bindgen (whisper-rs-sys) needs libclang for every variant.
    $clang = Join-Path $Toolchain 'libclang\clang\native'
    if (-not (Test-Path (Join-Path $clang 'libclang.dll'))) { throw "libclang missing at $clang (not downloaded automatically)." }
    $env:LIBCLANG_PATH = $clang
    # whisper.cpp builds with CMake; Visual Studio's own copy is used when none is on PATH.
    if (-not (Get-Command cmake -ErrorAction SilentlyContinue)) {
        $found = Get-ChildItem "${env:ProgramFiles(x86)}\Microsoft Visual Studio\*\*\Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin\cmake.exe" -ErrorAction SilentlyContinue | Select-Object -First 1
        if (-not $found) { throw 'cmake not found (install the Visual Studio CMake component or put cmake on PATH).' }
        $env:PATH = "$($found.DirectoryName);$env:PATH"
    }
    if ($Which -eq 'vulkan') {
        if (-not (Test-Path (Join-Path $Toolchain 'sdk\Bin\glslc.exe'))) { throw "Vulkan toolchain missing at $Toolchain\sdk (not downloaded automatically)." }
        $env:VULKAN_SDK = Join-Path $Toolchain 'sdk'
    }
}

function Invoke-Step([string]$Label, [scriptblock]$Block) {
    Write-Host "==> $Label"
    & $Block
    if ($LASTEXITCODE -ne 0) { throw "Step failed ($LASTEXITCODE): $Label" }
}

function Get-ExeName([string]$Which) { if ($Which -eq 'vulkan') { 'vozvi-desktop.exe' } else { 'vozvi-desktop-cpu.exe' } }

switch ($Command) {
    'storage' {
        $areas = [ordered]@{
            'source (repo, no node_modules/target)' = (Get-Bytes $Repo) - (Get-Bytes "$Repo\node_modules") - (Get-Bytes "$Repo\src-tauri\target")
            'node_modules'                          = Get-Bytes "$Repo\node_modules"
            'repo src-tauri\target (legacy/evidence)' = Get-Bytes "$Repo\src-tauri\target"
            'gt (build artifacts)'                  = Get-Bytes $Gt
            'toolchain'                             = Get-Bytes $Toolchain
            'dist-local (apps + models)'            = Get-Bytes $Dist
            '  of which models'                     = Get-Bytes $Models
        }
        $areas.GetEnumerator() | ForEach-Object { '{0,9:N3} GiB  {1}' -f ($_.Value / $GiB), $_.Key }
        $total = (Get-Bytes $Root)
        '{0,9:N3} GiB  PROJECT TOTAL ({1}; hard-linked files are counted per name)' -f ($total / $GiB), $Root
        '{0,9:N3} GiB  free on the drive' -f ((Get-PSDrive -Name $Root.Substring(0, 1)).Free / $GiB)
        if ($areas['gt (build artifacts)'] -gt 8 * $GiB) { Write-Warning 'Build artifacts exceed 8 GiB: run scripts\dev\clean.ps1 (dry run) to see what can be removed.' }
        if ($total -gt 10 * $GiB) { Write-Warning 'Project exceeds the 10 GiB working budget.' }
    }
    'models' {
        $manifest = Get-Content (Join-Path $PSScriptRoot 'models.json') -Raw | ConvertFrom-Json
        $bad = 0
        foreach ($model in $manifest.models) {
            $path = Join-Path $Models $model.file
            if (-not (Test-Path $path)) { Write-Host ('MISSING  {0}  (place it in {1}; models are never downloaded automatically)' -f $model.file, $Models); $bad++; continue }
            $hash = (Get-FileHash $path -Algorithm SHA256).Hash.ToLower()
            if ($hash -eq $model.sha256) { Write-Host ('OK       {0}  {1:N0} MiB  {2}' -f $model.file, ((Get-Item $path).Length / 1MB), $model.role) }
            else { Write-Host ('BAD HASH {0}  {1}' -f $model.file, $hash); $bad++ }
        }
        if ($bad) { exit 1 }
    }
    'build' {
        Use-BuildEnvironment $Variant
        $stamp = Join-Path $Gt 'release\.variant'
        if (Test-Path -LiteralPath $stamp) { Set-Content -LiteralPath $stamp -Value '' }
        Push-Location $Repo
        try {
            if ($Variant -eq 'vulkan') { Invoke-Step 'tauri build (vulkan)' { corepack pnpm tauri build --no-bundle --features vulkan -- --locked } }
            else { Invoke-Step 'tauri build (cpu)' { corepack pnpm tauri build --no-bundle -- --locked } }
        } finally { Pop-Location }
        $built = Join-Path $Gt 'release\vozvi-desktop.exe'
        Set-Content -LiteralPath $stamp -Value $Variant
        '{0}  {1:N1} MiB  {2}' -f (Get-FileHash $built -Algorithm SHA256).Hash.ToLower(), ((Get-Item $built).Length / 1MB), $built
        # The next variant overwrites this file, so publish right away when asked.
        if ($Publish) { & $PSCommandPath publish -Variant $Variant }
    }
    'publish' {
        $built = Join-Path $Gt 'release\vozvi-desktop.exe'
        if (-not (Test-Path $built)) { throw "Nothing built at $built" }
        $stamp = Join-Path $Gt 'release\.variant'
        $made = if (Test-Path $stamp) { (Get-Content -LiteralPath $stamp -Raw).Trim() } else { $null }
        if ($made -ne $Variant) { throw "gt\release was last built as '$made', not '$Variant'. Build the variant first (nothing was changed)." }
        $target = Join-Path $Dist (Get-ExeName $Variant)
        New-Item -ItemType Directory -Force $Dist | Out-Null
        $running = Get-Process -Name 'vozvi-desktop*' -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $target }
        if ($running) { throw "$target is in use (process $($running.Id)); close it first or publish later. Nothing was changed." }
        # Verify the same-volume staging file before replacing the live executable.
        $staged = "$target.$([guid]::NewGuid().ToString('N')).new"
        try {
            Copy-Item -LiteralPath $built -Destination $staged
            $builtHash = (Get-FileHash -LiteralPath $built -Algorithm SHA256).Hash
            if ((Get-FileHash -LiteralPath $staged -Algorithm SHA256).Hash -ne $builtHash) {
                throw 'Copy does not match the build.'
            }
            if (Test-Path -LiteralPath $target) {
                $oldHash = (Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash
                if ($oldHash -ne $builtHash) {
                    $previous = Join-Path $Dist 'previous'
                    New-Item -ItemType Directory -Force $previous | Out-Null
                    $base = [IO.Path]::GetFileNameWithoutExtension((Get-ExeName $Variant))
                    $old = $oldHash.ToLower().Substring(0, 8)
                    $backup = Join-Path $previous "$base-$old.exe"
                    if ((Test-Path -LiteralPath $backup) -and
                        (Get-FileHash -LiteralPath $backup -Algorithm SHA256).Hash -ne $oldHash) {
                        throw "Previous executable has an unexpected hash: $backup"
                    }
                    # An executable can still be mapped when process enumeration is restricted.
                    try {
                        $handle = [IO.File]::Open($target, 'Open', 'ReadWrite', 'None')
                        $handle.Dispose()
                    } catch {
                        throw "Cannot open $target exclusively. Close it before publishing or check write access."
                    }
                    [IO.File]::Replace($staged, $target, $backup)
                }
            } else {
                [IO.File]::Move($staged, $target)
            }
            '{0}  {1}' -f (Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash.ToLower(), $target
        } finally {
            if (Test-Path -LiteralPath $staged) { Remove-Item -LiteralPath $staged -Force }
        }
    }
    'rollback' {
        $previous = Join-Path $Dist 'previous'
        $available = @(Get-ChildItem $previous -Filter '*.exe' -ErrorAction SilentlyContinue)
        if (-not $Name) { 'Executables in {0}:' -f $previous; $available | ForEach-Object { '  {0}  {1:N1} MiB' -f $_.Name, ($_.Length / 1MB) }; return }
        $exe = Join-Path $previous $Name
        if (-not (Test-Path -LiteralPath $exe)) { throw "No such file in ${previous}: $Name" }
        $manifest = Get-Content (Join-Path $PSScriptRoot 'models.json') -Raw | ConvertFrom-Json
        foreach ($model in $manifest.models) {
            $link = Join-Path $previous $model.file
            $source = Join-Path $Models $model.file
            if ($Remove) {
                # Only a name that is a hard link of the shared model is removed; a real file is never touched.
                if ((Test-Path $link) -and ((& fsutil hardlink list $link 2>$null) -match [regex]::Escape('dist-local\models\' + $model.file))) { Remove-Item -LiteralPath $link -Force; "removed link $link" }
            } elseif (-not (Test-Path $link)) {
                if (-not (Test-Path $source)) { throw "Model missing from the shared folder: $source" }
                New-Item -ItemType HardLink -Path $link -Target $source | Out-Null
                "linked $($model.file) (no extra disk space)"
            }
        }
        if (-not $Remove) { "Run: $exe  (executables here are never modified; remove the links with: vozvi.ps1 rollback -Name $Name -Remove)" }
    }
    'cargo' {
        Use-BuildEnvironment $Variant
        Push-Location "$Repo\src-tauri"
        try { cargo ($CargoArgs -split '\s+') } finally { Pop-Location }
        exit $LASTEXITCODE
    }
    'validate' {
        Push-Location $Repo
        try {
            Invoke-Step 'pnpm lint' { corepack pnpm lint }
            Invoke-Step 'pnpm typecheck' { corepack pnpm typecheck }
            Invoke-Step 'pnpm test' { corepack pnpm test }
            Invoke-Step 'pnpm build' { corepack pnpm build }
            Use-BuildEnvironment 'cpu'
            $manifest = 'src-tauri\Cargo.toml'
            Invoke-Step 'cargo fmt --check' { cargo fmt --manifest-path $manifest --check }
            Invoke-Step 'cargo check' { cargo check --locked --manifest-path $manifest }
            Invoke-Step 'cargo clippy' { cargo clippy --locked --manifest-path $manifest --all-targets -- -D warnings }
            Invoke-Step 'cargo test' { cargo test --locked --manifest-path $manifest }
            if ($Vulkan) {
                Use-BuildEnvironment 'vulkan'
                Invoke-Step 'cargo test (vulkan)' { cargo test --locked --manifest-path $manifest --features vulkan }
                Invoke-Step 'cargo check (vulkan)' { cargo check --locked --manifest-path $manifest --features vulkan }
                Invoke-Step 'cargo clippy (vulkan)' { cargo clippy --locked --manifest-path $manifest --all-targets --features vulkan -- -D warnings }
            }
        } finally { Pop-Location }
        Write-Host 'All checks passed.'
    }
}
