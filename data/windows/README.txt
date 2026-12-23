CC Manager for Windows
======================

CC Manager keeps its sessions in tmux, which Windows does not have. On Windows it
therefore runs in WSL, beside Claude Code, and manages the Claude Code sessions
there. This folder holds the Linux program and a launcher for Windows.

You need
  - WSL with a Linux distribution  (wsl --install)
  - in WSL: tmux 3.2 or newer, and Claude Code

Install
  Right-click install.ps1 and choose "Run with PowerShell", or run:

    powershell -ExecutionPolicy Bypass -File install.ps1

  It copies the program to ~/.local/bin/cc-manager in WSL and puts cc-manager.cmd
  on your PATH. Open a new terminal (Windows Terminal is the best choice) and run:

    cc-manager

  Another distribution than the default one:  install.ps1 -Distribution Ubuntu
  Remove it again:                            install.ps1 -Uninstall

Good to know
  - Sessions started in PowerShell or cmd, outside WSL, are not seen.
  - Inside WSL, cc-manager is an ordinary Linux program: run it there directly.
  - Start at login and desktop notifications need systemd and a notification
    program in WSL. The [notify] command of the configuration runs for every
    event and can start a Windows program instead.

Documentation: https://github.com/TheElevatedOne/cc-manager
