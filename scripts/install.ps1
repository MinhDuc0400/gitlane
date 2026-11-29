# Build Gitlane from source on this PC and run its installer.
#
# Usage (from the repository root, in PowerShell):
#   scripts\install.ps1
#   scripts\install.ps1 -CheckOnly   # only check the requirements, build nothing
#
# The script does not change your PATH or your PowerShell profile. If a tool is
# not found right after you installed it, open a new terminal (see README.md,
# "Install on Windows").
param(
    [switch]$CheckOnly
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

function Fail([string]$Message) {
    [Console]::Error.WriteLine("error: $Message")
    exit 1
}

function Test-Command([string]$Name) {
    return [bool](Get-Command -Name $Name -ErrorAction SilentlyContinue)
}

function Test-MsvcLinker {
    # Visual Studio Build Tools put link.exe in a versioned folder that is not on PATH
    # in a normal terminal, so ask vswhere for the installation first.
    $programFilesX86 = ${env:ProgramFiles(x86)}
    if ($programFilesX86) {
        $vswhere = Join-Path -Path $programFilesX86 -ChildPath 'Microsoft Visual Studio\Installer\vswhere.exe'
        if (Test-Path -LiteralPath $vswhere) {
            $installPath = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
            if (($LASTEXITCODE -eq 0) -and $installPath) {
                return $true
            }
        }
    }
    return (Test-Command 'link.exe')
}

Push-Location -LiteralPath (Join-Path -Path $PSScriptRoot -ChildPath '..')
try {
    # A 32-bit PowerShell on 64-bit Windows reports x86 in PROCESSOR_ARCHITECTURE; the real
    # architecture is in PROCESSOR_ARCHITEW6432 then.
    $architecture = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
    if ($architecture -ne 'AMD64') {
        Fail "Gitlane is built for 64-bit Windows (x64); this PC reports $architecture."
    }

    if (-not (Test-Command 'git')) {
        Fail 'git not found. Install Git for Windows: https://git-scm.com/download/win (or: winget install --id Git.Git -e), then open a new terminal.'
    }
    if (-not (Test-Command 'cargo')) {
        Fail 'cargo not found. Install Rust with rustup: https://rustup.rs (or: winget install --id Rustlang.Rustup -e), then open a new terminal.'
    }
    if (-not (Test-Command 'node')) {
        Fail 'node not found. Install Node 22 or later: winget install --id OpenJS.NodeJS.LTS -e (or https://nodejs.org), then open a new terminal.'
    }
    if (-not (Test-MsvcLinker)) {
        Fail 'The MSVC linker (link.exe) was not found. Install Visual Studio Build Tools with the "Desktop development with C++" workload: winget install --id Microsoft.VisualStudio.2022.BuildTools -e --override "--passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"'
    }

    if (-not (Test-Command 'pnpm')) {
        if (Test-Command 'corepack') {
            & corepack enable
            if ($LASTEXITCODE -ne 0) {
                Fail 'corepack enable failed. Try an administrator terminal, or install pnpm yourself: npm install -g pnpm@9.15.9'
            }
            & corepack prepare pnpm@9.15.9 --activate
            if ($LASTEXITCODE -ne 0) {
                Fail 'corepack prepare pnpm@9.15.9 failed. Install pnpm yourself: npm install -g pnpm@9.15.9'
            }
        }
        else {
            Fail 'pnpm not found. Install it: npm install -g pnpm@9.15.9'
        }
        if (-not (Test-Command 'pnpm')) {
            Fail 'pnpm was enabled but is still not found. Open a new terminal and run this script again.'
        }
    }

    if ($CheckOnly) {
        Write-Host 'All requirements are present.'
        exit 0
    }

    Write-Host '==> Installing JavaScript dependencies (locked)'
    & pnpm install --frozen-lockfile
    if ($LASTEXITCODE -ne 0) {
        Fail 'pnpm install failed.'
    }

    Write-Host '==> Building the Gitlane installer (release, NSIS bundle only)'
    & pnpm tauri build --bundles nsis
    if ($LASTEXITCODE -ne 0) {
        Fail 'pnpm tauri build failed.'
    }

    $bundleDir = Join-Path -Path (Get-Location).Path -ChildPath 'target\release\bundle\nsis'
    $setup = $null
    if (Test-Path -LiteralPath $bundleDir) {
        $setup = Get-ChildItem -LiteralPath $bundleDir -Filter '*-setup.exe' -File |
            Sort-Object -Property LastWriteTime -Descending |
            Select-Object -First 1
    }
    if (-not $setup) {
        Fail "The build finished but no *-setup.exe was found in $bundleDir."
    }

    Write-Host "==> Running the installer: $($setup.FullName)"
    # Not -Wait: that also waits for the installer's descendants, such as the app it launches at the end.
    $installer = Start-Process -FilePath $setup.FullName -PassThru
    $installer.WaitForExit()
    if ($installer.ExitCode -ne 0) {
        Fail "The installer exited with code $($installer.ExitCode)."
    }

    Write-Host ''
    Write-Host 'Installed Gitlane for the current user (Start menu: Gitlane).'
    Write-Host 'First launch: Windows SmartScreen may show "Windows protected your PC" (the app is not signed). If it does, choose More info, then Run anyway.'
}
finally {
    Pop-Location
}
