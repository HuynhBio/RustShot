<#
.SYNOPSIS
    RustShot Windows dependency checker, Zero-Bloat policy verifier, and builder.
.EXAMPLE
    .\scripts\build.ps1
    .\scripts\build.ps1 -Fresh
    .\scripts\build.ps1 -Profile release
    .\scripts\build.ps1 -CheckOnly
    .\scripts\build.ps1 -SkipTests -MaxSizeKB 250
#>
[CmdletBinding()]
param(
    [ValidateSet("release-min", "release", "dev")]
    [string]$Profile = "release-min",
    [switch]$SkipTests,
    [switch]$CheckOnly,
    [switch]$Fresh,
    [int]$MaxSizeKB = 1024
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $RepoRoot

function Write-Step([string]$Msg) { Write-Host "`n==> $Msg" -ForegroundColor Cyan }
function Write-Ok([string]$Msg)   { Write-Host "  [OK] $Msg" -ForegroundColor Green }
function Write-Warn([string]$Msg) { Write-Host "  [WARN] $Msg" -ForegroundColor Yellow }
function Write-Fail([string]$Msg) { Write-Host "  [FAIL] $Msg" -ForegroundColor Red; exit 1 }

try {
    if ($Fresh) {
        Write-Step "0. Checking & updating latest source code (-Fresh)"
        if (-not (Get-Command git -ErrorAction SilentlyContinue)) {
            Write-Fail "git not found. Install git to use -Fresh."
        }
        $inRepo = (& git rev-parse --is-inside-work-tree 2>$null)
        if ($LASTEXITCODE -ne 0 -or $inRepo -ne "true") {
            Write-Fail "Not a git repository."
        }
        $branch = (& git rev-parse --abbrev-ref HEAD)
        & git fetch --prune
        if ($LASTEXITCODE -ne 0) { Write-Fail "git fetch failed (check network/remote)." }
        $localRev = (& git rev-parse HEAD)
        $remoteRev = (& git rev-parse "@{u}" 2>$null)
        if ($LASTEXITCODE -eq 0 -and $remoteRev) {
            if ($localRev -eq $remoteRev) {
                $shortRev = (& git rev-parse --short HEAD)
                Write-Ok "Already up to date on '$branch' ($shortRev)"
            } else {
                $dirty = (& git status --porcelain --untracked-files=no)
                if ($dirty) {
                    Write-Fail "Tracked local changes detected; commit or stash them before running -Fresh."
                }
                $oldShort = (& git rev-parse --short HEAD)
                & git pull --ff-only
                if ($LASTEXITCODE -ne 0) { Write-Fail "git pull --ff-only failed (branch diverged from upstream)." }
                $newShort = (& git rev-parse --short HEAD)
                Write-Ok "Updated '$branch': $oldShort -> $newShort"
            }
        } else {
            Write-Warn "No upstream tracking branch set for '$branch'; skipping pull."
        }
    }

    Write-Step "1. Checking Rust toolchain & Windows build tools"

    if (-not (Get-Command rustc -ErrorAction SilentlyContinue)) {
        Write-Fail "rustc not found. Install Rust via https://rustup.rs"
    }
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        Write-Fail "cargo not found. Install Rust via https://rustup.rs"
    }
    $rustcVer = (& rustc --version)
    $cargoVer = (& cargo --version)
    Write-Ok "$rustcVer"
    Write-Ok "$cargoVer"

    if ($Profile -eq "release-min") {
        if ($rustcVer -notmatch "nightly") {
            Write-Fail "Active rustc is not nightly ('$rustcVer'). Ensure rustup honors rust-toolchain.toml."
        }
        Write-Ok "Pinned nightly toolchain active (rust-toolchain.toml)"

        if (Get-Command rustup -ErrorAction SilentlyContinue) {
            $components = (& rustup component list --installed) -join "`n"
            if ($components -notmatch "rust-src") {
                Write-Fail "Component 'rust-src' missing. Run: rustup component add rust-src"
            }
            Write-Ok "Component 'rust-src' installed"
        }
    }

    $rcCmd = Get-Command rc.exe -ErrorAction SilentlyContinue
    if ($rcCmd) {
        Write-Ok "Windows SDK resource compiler (rc.exe) found"
    } else {
        Write-Warn "rc.exe not on PATH (shot-app/build.rs will search Windows Kits automatically)"
    }

    Write-Step "2. Verifying Zero-Bloat dependency policy (AGENTS.md)"

    $forbidden = @(
        "tokio", "async-std", "reqwest", "ureq", "hyper", "rustls",
        "serde", "toml", "clap", "structopt", "regex",
        "image", "png", "jpeg-decoder", "ab_glyph", "fontdue",
        "egui", "iced", "slint", "gpui", "gtk", "tauri", "winit", "wgpu", "pixels", "softbuffer"
    )
    $manifests = Get-ChildItem -Path $RepoRoot -Filter "Cargo.toml" -Recurse |
        Where-Object { $_.FullName -notmatch "\\target(-min)?\\" }

    foreach ($m in $manifests) {
        $text = Get-Content -Path $m.FullName -Raw
        foreach ($crate in $forbidden) {
            if ($text -match "(?m)^\s*$([regex]::Escape($crate))\s*=") {
                Write-Fail "Forbidden crate '$crate' found in $($m.FullName)"
            }
        }
    }
    Write-Ok "Zero forbidden crates found across $($manifests.Count) Cargo.toml files"

    if ($CheckOnly) {
        Write-Step "CheckOnly mode complete. Environment is ready."
        exit 0
    }

    Write-Step "3. Running workspace check & unit tests"
    & cargo check --workspace
    if ($LASTEXITCODE -ne 0) { Write-Fail "cargo check --workspace failed" }
    Write-Ok "cargo check --workspace passed"

    if (-not $SkipTests) {
        & cargo test --workspace
        if ($LASTEXITCODE -ne 0) { Write-Fail "cargo test --workspace failed" }
        Write-Ok "cargo test --workspace passed"
    } else {
        Write-Warn "Unit tests skipped (-SkipTests)"
    }

    Write-Step "4. Building RustShot.exe (profile: $Profile)"
    $exePath = ""
    switch ($Profile) {
        "release-min" {
            # Auto-detect `-Z panic-immediate-abort` (Rust 1.90+ nightly) vs legacy `-Z build-std-features`.
            $zHelp = (& cargo -Z help 2>&1) -join "`n"
            if ($zHelp -match "panic-immediate-abort") {
                $env:CARGO_PROFILE_RELEASE_MIN_PANIC = "immediate-abort"
                & cargo build -p shot-app --profile release-min `
                    --target x86_64-pc-windows-msvc --target-dir target-min `
                    -Z build-std=std,panic_abort -Z panic-immediate-abort
                Remove-Item Env:CARGO_PROFILE_RELEASE_MIN_PANIC -ErrorAction SilentlyContinue
            } else {
                & cargo build -p shot-app --profile release-min `
                    --target x86_64-pc-windows-msvc --target-dir target-min `
                    -Z build-std=std,panic_abort -Z build-std-features=panic_immediate_abort
            }
            if ($LASTEXITCODE -ne 0) { Write-Fail "release-min build failed" }
            $exePath = Join-Path $RepoRoot "target-min\x86_64-pc-windows-msvc\release-min\RustShot.exe"
        }
        "release" {
            & cargo build -p shot-app --release
            if ($LASTEXITCODE -ne 0) { Write-Fail "release build failed" }
            $exePath = Join-Path $RepoRoot "target\release\RustShot.exe"
        }
        "dev" {
            & cargo build -p shot-app
            if ($LASTEXITCODE -ne 0) { Write-Fail "dev build failed" }
            $exePath = Join-Path $RepoRoot "target\debug\RustShot.exe"
        }
    }

    if (-not (Test-Path $exePath)) {
        Write-Fail "Expected binary not found at: $exePath"
    }

    $bytes = (Get-Item $exePath).Length
    $kb = [math]::Round($bytes / 1024.0, 2)
    Write-Step "5. Build summary & KPI Gate"
    Write-Ok "Output : $exePath"
    Write-Ok "Size   : $kb KB ($bytes bytes)"

    if ($Profile -eq "release-min" -and $kb -gt $MaxSizeKB) {
        Write-Fail "Binary size ($kb KB) exceeds KPI Gate (< $MaxSizeKB KB)!"
    }
    if ($Profile -eq "release-min") {
        Write-Ok "KPI Gate passed ($kb KB <= $MaxSizeKB KB)"
    }
}
finally {
    Pop-Location
}

