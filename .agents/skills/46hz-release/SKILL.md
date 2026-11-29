---
name: 46hz-release
description: >-
  For maintainers: prepare and publish a 46Hz release: version bump, curated Korean release notes, gates, Linux musl binaries and
  images built in WSL2, Windows Server zips, SHA256SUMS, a signed tag and the GitHub release. Use for any vX.Y.Z.
  Tagging, publishing and pushing images always need the representative's explicit OK.
---

# Release a version

For maintainers. The version bump, the notes, the gates and the Windows Server zips are done by hand, as below; the
bump and the notes land through a pull request like every change (AGENTS.md section 5). Pushing a `v*` tag then
starts `.github/workflows/release.yml` on GitHub-hosted runners: it builds the static musl Linux archives and the
container images and creates or updates the GitHub release. When hosted runners are not available, build the Linux
archives locally as below and create the release by hand. Ask the representative before tagging, before
`gh release create`, and before pushing any image.

## 1. Version and notes
- Bump in one commit: `Cargo.toml` `[workspace.package] version`, root `package.json`, `apps/web/package.json`,
  `package-lock.json` (root entries), MAUI `ApplicationDisplayVersion` (and `ApplicationVersion`, the Android
  versionCode, for a store build), WinUI `<Version>` and `app.manifest` `assemblyIdentity`. The OpenAPI `info.version`
  and the generated headers follow from `npm run contracts`.
- Curated notes in Korean: `.github/release-notes/<tag>.md` (release.yml uses it instead of `--generate-notes`).
  Say what ships, what changed for operators (breaking changes, new production requirements, migrations), known
  limits and how it was verified. Never proprietary business, monetization or unpublished trademark details
  (AGENTS.md section 1). A draft carries a visible "초안" line under its title: remove that line before tagging,
  because release.yml publishes the file as it is.

## 2. Gates at the release commit
All of AGENTS.md section 2's gates, PostgreSQL included, plus `npm run verify:maui`, `npm run verify:winui` and
`npm run verify:mgr`, and CI green on the pushed commit (`gh run list -L 4`). The Windows zip also
carries the server manager (`Hz46.Mgr.exe`), `deploy/windows/CHECKLIST.md` and the operator scripts; update the
curated notes' list of zip contents. Raising the compat baseline (`npm run codegen -- --raise-compat-baseline`) is
not a release step: it turns `T?` response members into required ones, so client code that handles their absence
stops compiling. Raise it in a pull request of its own, together with that code (AGENTS.md section 2).

## 3. Linux binaries and images (WSL2)
From PowerShell (see 46hz-windows-shell for why `--exec`). Take the distro name from `wsl -l -v`; a new or rebuilt distro needs `scripts/wsl/setup-toolchain.sh` first (scripts/wsl/README.md):

```powershell
$repo = '/mnt/c/<path to this checkout>'; $distro = '<distro>'   # the checkout as WSL sees it
wsl.exe -d $distro -u root --exec bash -lc "bash $repo/scripts/release/wsl-build-linux.sh $repo <commit>"
wsl.exe -d $distro -u root --exec bash -lc "bash $repo/scripts/release/wsl-package-linux.sh <tag>"
wsl.exe -d $distro -u root --exec bash -lc "bash $repo/scripts/release/wsl-build-images.sh <version>"
```

The scripts clone the checkout at that commit (uncommitted work is not included), smoke-test both architectures
(`verify_backend`, the embedded UI, a signed indexer directory), package like release.yml and build the images
cache-only. The images are not pushed unless the representative asks.

## 4. Windows Server zips (llvm-mingw builds)
Release zips are built with the `*-pc-windows-gnullvm` targets, so they load only Windows' own DLLs
(`docs/development.md`, "Windows의 툴체인"). On a Windows on Arm PC whose Rust host is the gnullvm toolchain:
```powershell
npm run package:windows        # 46hz-<version>-windows-arm64.zip (+ smoke test)
npm run package:windows:x64    # production is x64 (smoke test under emulation)
```
Both land in `target\package\` with a `.sha256` each.

## 5. One folder, one SHA256SUMS
Copy the two `.tar.gz` (from WSL `/root/release-out/dist`) and the two zips into one folder and write `SHA256SUMS`
with LF line endings (`<sha256>  <file>` per line). Check it in WSL with `sha256sum -c SHA256SUMS`.

## 6. Tag and publish (only after the representative says so)
```powershell
git -c gpg.ssh.program=C:/WINDOWS/System32/OpenSSH/ssh-keygen.exe tag -s <tag> -m "46Hz <tag>"
git push origin <tag>
gh release create <tag> <files...> SHA256SUMS --verify-tag --title "46Hz <tag>" --notes-file .github/release-notes/<tag>.md
```
Pushing the tag also starts release.yml. When that run completes on GitHub-hosted runners, it replaces the Linux
archives with its own and pushes the images to ghcr.io; it keeps the notes, the Windows zips and their SHA256SUMS
lines.
