# 재현 가능한 빌드와 출처 증명 (Reproducible Builds & SLSA)

46Hz 릴리스 바이너리와 패키지는 같은 커밋과 같은 툴체인에서 다시 빌드하면 **비트 단위로 동일한 해시(SHA-256)**가 나오도록 설계되어 있어요. 공식 GitHub 릴리스 산출물과 컨테이너 이미지는 GitHub **SLSA Build Provenance** 증명(`actions/attest`)도 함께 발급해요.

## 1. 4자리 빌드 버전 (`v<major>.<minor>.<patch>.<N>`)

운영 중인 바이너리와 웹 홈 화면 하단, 네이티브 앱 설정 화면은 4자리 빌드 버전을 보고해요.

- `<major>.<minor>.<patch>`: 루트 `Cargo.toml`의 워크스페이스 버전(예: `1.2.0`).
- `<N>`: `v<major>.<minor>.<patch>` 태그 이후 `HEAD`까지의 커밋 수(`git rev-list --count v<base>..HEAD`). 태그 시점에서는 `0`, 태그 이후 세 번째 커밋은 `1.2.0.3`이 돼요.
- Git 저장소가 없는 소스 아카이브나 컨테이너 빌드에서는 환경 변수 `HZ_BUILD_NUMBER=<N>`(또는 .NET `-p:HzBuildNumber=<N>`)으로 같은 값을 전달할 수 있어요.
- 빌드 시각이나 CI 실행 횟수는 전혀 쓰지 않으므로 버전 문자열 자체가 100% 결정론적이에요.

## 2. 재현성을 보장하는 장치

| 대상 | 적용된 결정론 장치 |
| :--- | :--- |
| Rust 바이너리 (`hz-server`, `hz-indexer`, `hz-unseal`) | `CARGO_INCREMENTAL=0`, `--locked`, `--remap-path-prefix`로 작업 경로·Cargo 홈·sysroot 제거, `CFLAGS_*`에 `-ffile-prefix-map`, Windows `gnullvm` PE 헤더 타임스탬프 제거(`-Wl,--no-insert-timestamp`), Linux `musl` ELF Build-ID 제거(`--build-id=none`) |
| 정적 웹 내보내기 (`apps/web/out`, `embed-web`) | `next.config.mjs`의 결정론적 `generateBuildId`, `build-export.mjs`의 정렬 순회·`<head>` 태그 순서 정규화·RFC 1952 gzip 헤더 정규화(`MTIME=0`, `OS=Unix`)·파일 mtime 통일, `rust-embed`의 `deterministic-timestamps` 기능 |
| 아카이브 (`.tar.gz`, `.zip`) | Linux: `tar --format=gnu --sort=name --mtime=@$SOURCE_DATE_EPOCH --owner=0 --group=0 --numeric-owner \| gzip -9n` / Windows: 정렬된 POSIX 경로·고정 UTC DOS 타임스탬프·deflate-9 표준 ZIP 라이터(`scripts/lib/reproducible.ts`) |
| .NET 네이티브 앱 (`Hz46.WinUI`, `Hz46.Mgr`, `Hz46.Unseal`, `Hz46.Maui`) | `<Deterministic>true</Deterministic>`, 릴리스 패키징 및 CI에서 `<ContinuousIntegrationBuild>true</ContinuousIntegrationBuild>` |

## 3. 직접 재현 검증하기

### Windows (`llvm-mingw`) 또는 로컬 호스트

서로 다른 경로의 임시 `CARGO_TARGET_DIR` 두 곳에서 시간차를 두고 두 번 빌드해 바이너리와 ZIP 해시가 완전히 같은지, 로컬 경로가 바이너리에 남지 않았는지 확인해요.

```bash
# 핵심 Rust 바이너리 3종 검증
npm run verify:reproducible

# 내장 웹 UI(`embed-web`) 포함 검증
npm run verify:reproducible -- --embed-web
```

### Linux 정적 바이너리 (`musl`)

같은 커밋에서 `scripts/ci/build-linux-binaries.sh`를 두 개의 다른 `CARGO_TARGET_DIR`로 실행해 해시를 비교해요.

```bash
CARGO_TARGET_DIR=/tmp/hz-repro-a HZ_SMOKE_TEST=0 bash scripts/ci/build-linux-binaries.sh x86_64-unknown-linux-musl /tmp/out-a
CARGO_TARGET_DIR=/tmp/hz-repro-b HZ_SMOKE_TEST=0 bash scripts/ci/build-linux-binaries.sh x86_64-unknown-linux-musl /tmp/out-b
sha256sum /tmp/out-a/hz-server /tmp/out-b/hz-server /tmp/out-a/hz-indexer /tmp/out-b/hz-indexer
```

## 4. GitHub SLSA 빌드 출처 증명 검증

공식 GitHub 릴리스 워크플로(`.github/workflows/release.yml`)는 태그(`v*`) 배포 시 Linux `.tar.gz` 아카이브, `SHA256SUMS`, GHCR 컨테이너 이미지에 SLSA Build Provenance 증명을 첨부해요. GitHub CLI(`gh`)로 누구나 서명과 빌드 출처를 검증할 수 있어요.

```bash
# 릴리스 아카이브 또는 SHA256SUMS 검증
gh attestation verify 46hz-v1.2.0-linux-x86_64.tar.gz --repo 46HzLtd/46Hz
gh attestation verify SHA256SUMS --repo 46HzLtd/46Hz

# GHCR 컨테이너 이미지 검증
gh attestation verify oci://ghcr.io/46hzltd/46hz-server:v1.2.0 --repo 46HzLtd/46Hz
```
