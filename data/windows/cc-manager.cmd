@echo off
rem CC Manager runs in WSL, where Claude Code and tmux are. This starts it there from
rem Windows Terminal, PowerShell or cmd, in a login shell, so that it finds claude and
rem tmux the way your terminal in WSL does. install.ps1 puts it on your PATH.
wsl.exe -e bash -lc "exec \"$HOME/.local/bin/cc-manager\" \"$@\"" cc-manager %*
