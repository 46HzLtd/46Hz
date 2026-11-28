@echo off
rem Starts the GitHub Actions runner that lives inside WSL (scripts/wsl/setup-ci-runner.sh) and keeps this window's
rem wsl.exe alive, so the distro (and its Docker service) stays up while the runner waits for jobs.
rem Usage: start-ci-runner.cmd [distro]   (no argument: the default WSL distro)
rem Close the window, or press Ctrl+C in it, to stop the runner.
setlocal
set "DISTRO_ARG="
if not "%~1"=="" set "DISTRO_ARG=-d %~1"
title 46Hz CI runner (WSL %~1)
wsl.exe %DISTRO_ARG% -u root --exec bash -lc "cd /root/actions-runner && RUNNER_ALLOW_RUNASROOT=1 exec ./run.sh"
