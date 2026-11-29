# WSL2: Linux 빌드와 Linux CI 러너

Windows 개발 PC(x86_64 · Arm64)에서 Linux가 필요한 일(정적 musl 바이너리, Docker 이미지, compose 검사)은 WSL2 안에서 합니다.
GitHub 호스티드 Linux 러너 없이도 CI의 Linux 작업과 릴리스 빌드를 이 PC에서 돌릴 수 있습니다.

배포판 이름은 고정하지 않습니다. `wsl -l -v`로 확인한 이름을 `<배포판>` 자리에 넣으세요.

## 1. 도구 설치 (한 번, 다시 돌려도 안전)

```powershell
wsl.exe -d <배포판> -u root --exec bash /mnt/c/Users/<사용자>/46Hz/scripts/wsl/setup-toolchain.sh
```

`setup-toolchain.sh`가 설치하는 것: 컴파일 도구(build-essential, clang, lld), Docker Engine과 buildx·compose(systemd
서비스), qemu-user와 binfmt 등록(다른 아키텍처 바이너리의 시험 실행), Node.js(공식 tarball, SHA-256 확인), Rust
stable(rustup, musl 타깃 둘과 llvm-tools). 끝에 버전을 출력하고, qemu 등록이 없으면 실패합니다.

- PowerShell에서는 `wsl.exe ... --exec`를 쓰세요. `wsl.exe -- <명령>`은 바깥 셸이 먼저 `$변수`를 비워 버립니다.
- 배포판을 새로 만들었다면 이 스크립트부터 다시 돌리면 됩니다.

## 2. Linux CI 러너

> 자체 호스팅 러너는 **비공개 사본에서만** 등록하세요. 공개 저장소에 등록하면 바깥에서 온 풀 리퀘스트가 워크플로를
> 고쳐서 이 PC에서 코드를 돌릴 수 있어요. 공개 저장소의 CI는 GitHub 호스티드 러너에서 돌아요.

`ci.yml`의 Docker·compose·Linux 바이너리 작업은 저장소 변수 `HZ_LINUX_RUNNER`가 가리키는 자체 호스팅 Linux 러너에서
돕니다(비공개 저장소일 때만). 변수가 비어 있으면 GitHub 호스티드 러너를 쓰거나, Windows 러너만 쓰는 동안에는
건너뜁니다.

```powershell
# 등록: 저장소 관리자 권한이 있는 gh로 등록 토큰(1시간 유효)을 받아 환경 변수로 넘깁니다(명령줄에 적지 않습니다)
$env:HZ_RUNNER_TOKEN = gh api -X POST repos/<소유자>/<저장소>/actions/runners/registration-token --jq .token
$env:WSLENV = 'HZ_RUNNER_TOKEN'
# 버전과 SHA-256은 https://github.com/actions/runner/releases 의 해당 릴리스 노트에서 가져옵니다
wsl.exe -d <배포판> -u root --exec bash /mnt/c/Users/<사용자>/46Hz/scripts/wsl/setup-ci-runner.sh <소유자>/<저장소> <버전> <sha256>
Remove-Item env:HZ_RUNNER_TOKEN, env:WSLENV

# 실행: 창을 닫거나 Ctrl+C를 누르면 멈춥니다. 이 창의 wsl.exe가 살아 있어야 배포판(과 Docker)이 꺼지지 않습니다
scripts\wsl\start-ci-runner.cmd <배포판>

# CI가 이 러너를 쓰게 하기 (레이블 기본값은 hz46-wsl-<arm64|x64>)
gh variable set HZ_LINUX_RUNNER -b hz46-wsl-arm64 -R <소유자>/<저장소>
```

- 러너는 배포판 안에서 root로 돌고(`/root/actions-runner`, 이 배포판은 빌드 전용), 작업 폴더는 `_work`, cargo 빌드
  캐시는 `_work/_cargo/<캐시 키>`에 남습니다(지워도 됩니다). 이미지 빌드 캐시는 buildx 빌더 `hz46-ci`가 들고 있고
  `docker buildx rm hz46-ci`로 비웁니다.
- 로그인할 때 자동 실행하려면 시작프로그램 폴더(`shell:startup`)에 `start-ci-runner.cmd <배포판>`을 가리키는 바로
  가기를 최소화 창(WindowStyle 7)으로 만듭니다. Windows 러너의 바로 가기와 같은 방식입니다
  ([`../windows-arm64/README.md`](../windows-arm64/README.md)).
- 러너를 없애려면: 창을 닫고, `gh variable delete HZ_LINUX_RUNNER`, GitHub 저장소 설정의 Runners에서 제거, 바로 가기
  삭제.
- 작업이 계속 대기(queued)로 남으면 러너 창이 닫혔는지 먼저 확인하세요
  (`gh api repos/<소유자>/<저장소>/actions/runners --jq '.runners[] | "\(.name) \(.status)"'`).

## 3. 릴리스 빌드

`scripts/release/wsl-build-linux.sh`, `wsl-package-linux.sh`, `wsl-build-images.sh`가 `release.yml`과 같은 방식으로
Linux 바이너리와 이미지를 만듭니다. 순서와 인자는 `.agents/skills/46hz-release/SKILL.md`에 있습니다.

## 4. 변이 테스트 (`cargo-mutants`)

`cargo-mutants`는 Windows on Arm `gnullvm` 타깃에서 빌드되지 않으므로 WSL2 안에서 `scripts/wsl/run-mutants.sh`로 돌립니다.
작업 트리 오염을 막기 위해 `/root/46Hz-mutants`에 깨끗한 복제본을 떠서 실행하고, 결과(`missed.txt`, `caught.txt`, `timeout.txt`, `unviable.txt`)를 `/root/mutants/<크레이트>/mutants.out`에 남깁니다(수십 분 걸리는 수시 점검이며 커밋 게이트는 아닙니다).

```powershell
# hz-seal 전체
wsl.exe -d <배포판> -u root --exec bash /mnt/c/Users/<사용자>/46Hz/scripts/wsl/run-mutants.sh /mnt/c/Users/<사용자>/46Hz hz-seal HEAD

# hz-core (staff 모듈)
wsl.exe -d <배포판> -u root --exec bash /mnt/c/Users/<사용자>/46Hz/scripts/wsl/run-mutants.sh /mnt/c/Users/<사용자>/46Hz hz-core HEAD "--file crates/hz-core/src/staff.rs"

# hz-server (auth / staff 모듈)
wsl.exe -d <배포판> -u root --exec bash /mnt/c/Users/<사용자>/46Hz/scripts/wsl/run-mutants.sh /mnt/c/Users/<사용자>/46Hz hz-server HEAD "--file crates/hz-server/src/auth.rs --file crates/hz-server/src/staff.rs"
```
