---
name: 46hz-release
description: >-
  For maintainers: prepare and publish a 46Hz release: version bump, curated Korean release notes, gates, Windows Server
  zips, Windows and Android clients, SHA256SUMS, a signed tag and a GitHub release that stays a draft until every file is
  there. Use for any vX.Y.Z.
  Tagging, publishing and pushing images always need the representative's explicit OK.
---

# Release a version

For maintainers. The version bump, the notes, the gates, the Windows Server zips and the clients are done by hand, as
below; the bump and the notes land through a pull request like every change (AGENTS.md section 5). Pushing a `v*` tag
then starts `.github/workflows/release.yml` on GitHub-hosted runners: it builds the static musl Linux archives, pushes
the container images to ghcr.io and puts the archives on the GitHub release. The release is a draft until every file is
on it (section 6), so nobody sees half of one. Ask the representative before tagging (the tag also pushes the images)
and before the draft is published.

## 1. Version and notes
- Bump in one commit: `Cargo.toml` `[workspace.package] version`, root `package.json`, `apps/web/package.json`,
  `package-lock.json` (root entries), MAUI `ApplicationDisplayVersion` (and `ApplicationVersion`, the Android
  versionCode, which goes up with every public APK), WinUI `<Version>` and `app.manifest` `assemblyIdentity`. The OpenAPI `info.version`
  and the generated headers follow from `npm run contracts`.
- Curated notes in Korean: `.github/release-notes/<tag>.md` (release.yml uses it instead of `--generate-notes`).
  Say what ships, what changed for operators (breaking changes, new production requirements, migrations), known
  limits and how it was verified. Never proprietary business, monetization or unpublished trademark details
  (AGENTS.md section 1). A draft carries a visible "초안" line under its title: remove that line before tagging,
  because the release shows the file as it is.
- Read the finished notes twice before the tag: once sentence by sentence against the code, and once as an operator who
  upgrades and then has to go back. The second reading finds what the first does not, such as what a restored backup
  brings back.

## 2. Gates at the release commit
All of AGENTS.md section 2's gates, PostgreSQL included, plus `npm run verify:maui`, `npm run verify:winui` and
`npm run verify:mgr`, and CI green on the pushed commit (`gh run list -L 4`). The Windows zip also
carries the server manager (`Hz46.Mgr.exe`), `deploy/windows/CHECKLIST.md` and the operator scripts; update the
curated notes' list of zip contents. Raising the compat baseline (`npm run codegen -- --raise-compat-baseline`) is
not a release step: it turns `T?` response members into required ones, so client code that handles their absence
stops compiling. Raise it in a pull request of its own, together with that code (AGENTS.md section 2).

Commit first, then start the gates, and leave `HEAD` where it is until they end: a test compares the commit built into
the server with `git rev-parse HEAD`. Before the tag, prove the packaging on the clean release branch with
`npm run package:windows -- --out <scratch folder>`; the real files are built again from `main`.

## 3. Linux binaries and images by hand (WSL2)
Only when hosted runners are not available: otherwise release.yml builds them (section 6).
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

## 4. Files built on the Windows PC
Build them from `main` at the release commit, without the `NEXT_PUBLIC_HZ_BRAND_*` variables (those name one operator's
service). Everything lands in `target\package\` with a `.sha256` each.

The server zips are built with the `*-pc-windows-gnullvm` targets, so they load only Windows' own DLLs
(`docs/development.md`, "Windows의 툴체인"). On a Windows on Arm PC whose Rust host is the gnullvm toolchain:
```powershell
npm run package:client:android   # first: the APK waits for the representative's signature
npm run package:windows          # 46hz-<version>.<build>-windows-arm64.zip (+ smoke test)
npm run package:windows:x64      # production is x64 (smoke test under emulation)
npm run package:client:winui     # 46hz-client-<version>.<build>-windows-{arm64,x64}.zip
```
The Android key belongs to the representative: never ask for its password, never read the keystore and never sign with
it. Without the signing variables `package:client:android` leaves an unsigned APK. Align it with
`zipalign -P 16 -f 4 <unsigned> <aligned>`, try the signing command with a throwaway key, and hand the representative the
aligned file and that command. Check what comes back with `apksigner verify --print-certs`: Signature Scheme v3 only, and
the same certificate as the last release.

## 5. One folder, one SHA256SUMS
Copy the files of this release into one empty folder and write `SHA256SUMS` with LF line endings
(`<sha256>  <file>` per line, one line for each file built on this PC). release.yml adds the lines of its Linux archives.
Archives built by hand (section 3) lie in WSL under `/root/release-out/dist`; they need their lines here. Check the list
in WSL with `sha256sum -c SHA256SUMS`.

## 6. Tag, draft, publish (only after the representative says so)
Start the builds of section 4 as soon as the release commit is on `main`, then push the tag and make the draft at once:
```powershell
git -c gpg.ssh.program=C:/WINDOWS/System32/OpenSSH/ssh-keygen.exe tag -s <tag> -m "46Hz <tag>"
git push origin <tag>
gh release create <tag> --draft --verify-tag --title "46Hz <tag>" --notes-file .github/release-notes/<tag>.md
```
release.yml looks for a release of that tag after its Linux builds, a few minutes later. It finds the draft and adds the
archives; without one it publishes a release that holds nothing but them.

1. Upload each file when it is ready, `SHA256SUMS` last: `gh release upload <tag> <file>`, and `--clobber` for
   `SHA256SUMS`, because release.yml has put its own there.
2. When the run is complete, run its last job once more. It joins the Linux lines with the ones you uploaded and attests
   the whole list, which the first time held only the archives:
   ```powershell
   gh run view <run> --json jobs -q '.jobs[] | select(.name=="GitHub release") | .databaseId'
   gh run rerun --job <that id>
   ```
3. Download the draft into an empty folder (`gh release download <tag> --dir <folder>`) and check it against
   `SHA256SUMS`: every file has its line, and every line its file.
4. Publish: `gh release edit <tag> --draft=false --latest` (a prerelease takes `--prerelease` and no `--latest`).

Without hosted runners no workflow helps: upload the archives of section 3 too and leave out step 2.
