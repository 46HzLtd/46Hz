---
name: 46hz-windows-shell
description: >-
  The traps of the 46Hz development PC (Windows on Arm, PowerShell, WSL2) and how to avoid them. Read before your
  first command in this repository: dev shell, Git Bash and Mandatory ASLR, PowerShell precedence and .NET current
  folder traps, line endings, WSL calls, signed commits, background jobs and server logs.
---

# 46Hz development PC: shell traps

The reference development PC is Windows 11 on Arm with PowerShell 7, the native ARM64 toolchain and WSL2 (one Ubuntu distro; take its name from `wsl -l -v`, it has changed before).
Each item below cost real time once.

## Before cargo, node, npm or dotnet
Start every PowerShell call that runs them with the dev shell (llvm-mingw, Rust gnullvm, .NET 11, JDK, Android SDK,
PostgreSQL), from the repository root:

```powershell
. .\scripts\windows-arm64\Enter-DevShell.ps1 *> $null
```

The dev shell is this PC's own set-up (it builds with llvm-mingw instead of MSVC), not a project requirement. On a PC
with the standard toolchain (rustup with the MSVC host, Node.js, the .NET SDK; x86_64 or Arm64) skip this line
(`docs/development.md`). The rest of this skill applies to any Windows PC.

PostgreSQL tests: `$env:HZ_TEST_DATABASE_URL = 'postgres://hz46@localhost:5432/hz46_test'` (service
`postgresql-18`). Without it the Postgres variants print "skipped" and still pass, so set it whenever storage,
scheduler or server code changed.

## Git Bash and Mandatory ASLR
The PC enforces Mandatory ASLR system-wide. Without an exception it relocates `msys-2.0.dll` and every MSYS fork dies
(`dofork: child -1 - forked process ... died unexpectedly, exit code 0xC0000142`, `fork: Resource temporarily
unavailable`). It is not DEP. `scripts/windows-arm64/Add-GitBashAslrExceptions.ps1` turns Mandatory ASLR off for Git's
MSYS programs only; it changes a security setting, so only the machine's owner runs it (elevated), never an agent.
If the fork error comes back (a Git update added programs), say so and show `-WhatIf`'s list; do not change
exploit protection yourself.
Still use PowerShell 7 (or the Read/Edit/Write/Grep tools) for commands: the dev shell lives there. The CI runner keeps
pwsh run steps and a plain-git checkout so CI does not depend on the exception, so CI run steps stay single commands
that behave the same in bash and pwsh.

## PowerShell traps
- **`,` binds tighter than `+`.** `@('a', 'b' + "`n" + 'c')` is `@(('a','b') + "`n" + 'c')`, not two strings. Build
  each string in its own variable, or use `"...${nl}..."` interpolation. A replacement built this way silently did
  nothing once.
- **.NET file APIs ignore `Set-Location`.** `[IO.File]::ReadAllText('relative\path')` resolves against the process's
  start folder. Always pass absolute paths to `[IO.File]`.
- **Check that a scripted replace really happened.** Guard with `if (-not $t.Contains($old)) { throw 'anchor' }` and
  look at `git diff --stat` afterwards. Prefer the Edit tool for multi-line source edits.
- **`$var` inside double quotes expands**, also inside here-strings for other programs. Use single quotes, or `` `$ ``.
- **Unicode line/paragraph separators** (U+2028/U+2029) typed into a command arrive as raw characters. Build them at
  run time (`[char]0x2028`).

## Line endings
`.gitattributes` enforces LF in the index and working tree for text files (`* text=auto eol=lf`), except `*.sln`,
`*.cmd`, and `*.bat` (`eol=crlf`). Preserve existing line endings when editing files (CRLF for `.sln`/`.cmd`/`.bat`,
LF everywhere else: `$nl = if ($t.Contains("`r`n")) { "`r`n" } else { "`n" }`). Migration checksums normalize line
endings as well.

## WSL2 (Linux builds, Docker)
Call it as `wsl.exe -d <distro> -u root --exec bash -lc '<command>'`. Plain `wsl.exe -- <command>` runs the line
through an outer shell first and expands bash's own `$vars` to nothing. Output may carry NUL characters: pipe through
`ForEach-Object { $_ -replace "`0", '' }`. After `scripts/wsl/setup-toolchain.sh` (scripts/wsl/README.md) the distro has Rust stable with both musl targets, Node 26, clang,
Docker with buildx and compose, and qemu-user (see the 46hz-release skill). A private copy's self-hosted Linux CI runner (named `<HOSTNAME>-WSL` by default) lives in the same distro and is started from Windows by `scripts\wsl\start-ci-runner.cmd`.

## Signed commits
A plain `git commit -S` fails with an empty "failed to write commit object". Use (with the maintainer's name and
GitHub noreply address, AGENTS.md section 5):

```powershell
git -c user.name=<name> -c user.email=<GitHub noreply address> `
    -c gpg.ssh.program=C:/WINDOWS/System32/OpenSSH/ssh-keygen.exe commit -S -F <message-file> -- <paths>
git push origin main
```

End the message with the agent's `Co-Authored-By` line. Commit everything in the tree (AGENTS.md section 5), except
work your own agents are still building and secrets. After the push, check CI with `gh run list -L 4`.

## Background jobs and servers
- Long gates: run them with the tool's background option and wait for the notification; do not poll with sleep.
- Never capture a started server's stdout/stderr through a pipe (it can hang the call). Use
  `Start-Process ... -RedirectStandardOutput <file> -RedirectStandardError <file> -PassThru -WindowStyle Hidden`, wait
  for `GET /api/v1/health`, and stop it by its pid afterwards.
- A throwaway development server: `HZ_BIND=127.0.0.1:<port>`, `HZ_DATABASE_PATH=<temp>\46hz.db`,
  `HZ_SETTINGS_OVERRIDE_PATH=<temp>\override.json`, no AI keys in the environment.

## Things only the representative does
Starting the Android emulator (adb only, never `adb reboot`), anything that needs computer use, downloads and
installs, accepting licences, tagging and publishing releases, pushing images, and pressing the EXIT hotline call
buttons in a UI test (never: a phone-link app on the PC could dial a crisis line).
