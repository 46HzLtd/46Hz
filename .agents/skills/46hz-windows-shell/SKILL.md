---
name: 46hz-windows-shell
description: >-
  Shell traps when working in this repository on Windows (PowerShell 7, WSL2) and how to avoid them. Read before your
  first command on a Windows PC: the machine's own notes, PowerShell precedence and .NET current folder traps, line
  endings, WSL calls, signed commits, background jobs and server logs.
---

# Working on Windows: shell traps

Commands run in PowerShell 7 (`pwsh`); Linux builds, Docker and anything that needs a POSIX toolchain run in WSL2 (take
the distro's name from `wsl -l -v`). Each item below cost real time once.

## Before your first command
Read `AGENTS.local.md` at the repository root if it exists. It is that machine's own, git-ignored note: what must be
loaded before cargo, node, npm or dotnet run there (a dev shell, environment variables, a test database) and which
settings an agent must not touch. The repository does not describe a particular PC; `docs/development.md` says what
the project needs on every platform.

PostgreSQL tests need `HZ_TEST_DATABASE_URL` (a throwaway database). Without it the Postgres variants print "skipped"
and still pass, so set it whenever storage, scheduler or server code changed.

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
Docker with buildx and compose, and qemu-user (see the 46hz-release skill).

## Git Bash
Do not rely on Git Bash or `sh` for commands: on a PC that enforces Mandatory ASLR system-wide every MSYS `fork` dies
(`exit code 0xC0000142`, `fork: Resource temporarily unavailable`). An agent never changes exploit protection or any
other security setting to get around it; only the machine's owner does.

## Commits and pull requests
Every change lands through a pull request, never by a push to `main`. AGENTS.md section 5 says which steps are a
contributor's (a branch of the fork; the contributor opens the pull request) and which a maintainer's (a branch of
this repository; the agent opens the pull request and it lands once its checks are green).

```powershell
git switch -c <topic-branch>
git commit -F <message-file> -- <paths>
git push -u origin <topic-branch>
gh pr create --base main --title "<title>" --body-file <body-file>
```

The commits of a pull request are signed (AGENTS.md section 5). On Windows a plain `git commit -S` can fail with an empty "failed to write commit
object" when Git's own `ssh-keygen` cannot run; point git at Windows OpenSSH:

```powershell
git -c gpg.ssh.program=C:/WINDOWS/System32/OpenSSH/ssh-keygen.exe commit -S -F <message-file> -- <paths>
```

End a commit message with the agent's `Co-Authored-By` line. A contributor's agent commits only the files of its
change and leaves everything else in the tree alone.

## Background jobs and servers
- Long gates: run them with the tool's background option and wait for the notification; do not poll with sleep.
- Never capture a started server's stdout/stderr through a pipe (it can hang the call). Use
  `Start-Process ... -RedirectStandardOutput <file> -RedirectStandardError <file> -PassThru -WindowStyle Hidden`, wait
  for `GET /api/v1/health`, and stop it by its pid afterwards.
- A throwaway development server: `HZ_BIND=127.0.0.1:<port>`, `HZ_DATABASE_PATH=<temp>\46hz.db`,
  `HZ_SETTINGS_OVERRIDE_PATH=<temp>\override.json`, no AI keys in the environment.

## Things an agent does not do on its own
Starting an Android emulator or rebooting a device (`adb reboot`), anything that needs computer use, downloads and
installs, accepting licences, and changing a machine's security settings: ask your user first. Tagging and
publishing releases and pushing images are for maintainers, and only on the representative's word (the 46hz-release
skill). Never press the EXIT hotline call buttons in a UI test: a phone dials the crisis line directly, and on a PC a
phone-link app can.
