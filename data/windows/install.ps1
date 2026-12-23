# Installs CC Manager on Windows. The program itself goes into WSL, where Claude Code and
# tmux run (~/.local/bin/cc-manager), and a launcher goes on your PATH, so that
# `cc-manager` works in Windows Terminal, PowerShell and cmd.
#
#   powershell -ExecutionPolicy Bypass -File install.ps1
#   powershell -ExecutionPolicy Bypass -File install.ps1 -Distribution Ubuntu
#   powershell -ExecutionPolicy Bypass -File install.ps1 -Uninstall
param(
    # The WSL distribution to install into; your default one when left out.
    [string]$Distribution = "",
    [switch]$Uninstall
)
$ErrorActionPreference = "Stop"

$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$target = Join-Path $env:LOCALAPPDATA "Programs\cc-manager"
$distro = @()
if ($Distribution) { $distro = @("-d", $Distribution) }

# Run a program in WSL, in the home directory there; true when it succeeded.
function Invoke-Wsl {
    # What the program prints is shown, not returned.
    & wsl.exe @distro --cd "~" -e @args | Out-Host
    return $LASTEXITCODE -eq 0
}

function Set-UserPath([bool]$With) {
    $path = [Environment]::GetEnvironmentVariable("Path", "User")
    $parts = @($path -split ";" | Where-Object { $_ -and ($_ -ne $target) })
    if ($With) { $parts += $target }
    [Environment]::SetEnvironmentVariable("Path", ($parts -join ";"), "User")
}

if ($Uninstall) {
    Invoke-Wsl rm -f .local/bin/cc-manager | Out-Null
    if (Test-Path $target) { Remove-Item -Recurse -Force $target }
    Set-UserPath $false
    Write-Host "CC Manager is removed. Its settings in WSL (~/.config/cc-manager) are kept."
    exit 0
}

if (-not (Get-Command wsl.exe -ErrorAction SilentlyContinue) -or -not (Invoke-Wsl true)) {
    Write-Host "WSL with a Linux distribution is needed: run 'wsl --install', restart, and run this again."
    exit 1
}

# The program, copied through the path WSL has for this folder.
$binary = (Join-Path $here "cc-manager") -replace "\\", "/"
$source = (& wsl.exe @distro -e wslpath -a $binary | Out-String).Trim()
if (-not $source) { throw "WSL could not find $binary" }
if (-not (Invoke-Wsl mkdir -p .local/bin)) { throw "could not create ~/.local/bin in WSL" }
if (-not (Invoke-Wsl install -m755 $source .local/bin/cc-manager)) { throw "could not copy cc-manager into WSL" }
$version = (& wsl.exe @distro --cd "~" -e .local/bin/cc-manager --version | Out-String).Trim()
if ($LASTEXITCODE -ne 0) { throw "cc-manager does not run in WSL" }

# The launcher.
New-Item -ItemType Directory -Force $target | Out-Null
$launcher = Get-Content -Raw (Join-Path $here "cc-manager.cmd")
if ($Distribution) { $launcher = $launcher.Replace("wsl.exe -e", "wsl.exe -d $Distribution -e") }
Set-Content -Path (Join-Path $target "cc-manager.cmd") -Value $launcher -NoNewline -Encoding Ascii
Set-UserPath $true

Write-Host "$version is installed in WSL; the launcher is $target\cc-manager.cmd."
Write-Host "Open a new terminal and run: cc-manager"

# What it needs there.
$missing = $false
if (-not (Invoke-Wsl bash -lc "command -v tmux >/dev/null")) {
    Write-Host "tmux is missing in WSL. Install it there, for example: sudo apt install tmux"
    $missing = $true
}
if (-not (Invoke-Wsl bash -lc "command -v claude >/dev/null")) {
    Write-Host "Claude Code is not found in WSL. Install it there, or set claude_bin in ~/.config/cc-manager/config.toml to where it is."
    $missing = $true
}
if ($missing) { exit 2 }
