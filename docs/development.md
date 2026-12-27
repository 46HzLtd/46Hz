# 개발 환경과 검증

개발 PC를 준비하고, 서버를 띄우고, 바꾼 것을 검증하는 방법을 적었어요.

[문서 안내로 돌아가기](../README.md#문서)

## 준비물

| 도구 | 버전 | 필요한 때 |
| :--- | :--- | :--- |
| Rust stable | 1.88 이상(`Cargo.toml` 기준) | 항상 |
| Node.js와 npm | 24 또는 26 이상(`package.json`의 `engines.node`) | 항상 |
| .NET SDK | 11([`global.json`](../global.json) `11.0.100`) | 네이티브 앱과 그 시험 |
| `maui-android` 워크로드, JDK 21, Android SDK | | Android 앱 |
| PostgreSQL | | PostgreSQL 저장 엔진 시험(기본 저장소는 내장 SQLite WAL) |
| Docker | | 컨테이너 이미지 |

`npm run doctor`가 이 PC의 도구를 저장소가 정한 버전과 견줘 줘요. 아무것도 바꾸지 않아요(에이전트용 JSON은 `-- --json`).

## 플랫폼별 준비

x86_64와 Arm64 모두에서 개발해요. 명령은 어디서나 같아요.

| 개발 PC | 준비 |
| :--- | :--- |
| **Linux** (x86_64 · arm64) | `rustup`과 Node.js |
| **Windows** (x86_64 · Arm64) | `rustup`, Node.js, .NET 11 SDK, 그리고 Rust가 쓸 llvm-mingw([Windows의 툴체인](#windows의-툴체인)). PowerShell 7에서 실행해요 |
| **macOS** | `rustup`과 Node.js |

- **CI가 확인하는 곳**: Linux x86_64(Rust, 웹, 공유 계약, `Hz46.Tests`, Docker 이미지, 정적 musl 바이너리; arm64용은 크로스 빌드)와 Windows on Arm(llvm-mingw로 빌드한 서버와 함께 Android 앱 빌드와 종단 검사, WinUI 앱과 열쇠 PC 앱의 ARM64 · x64 빌드, WinUI 앱의 실행 검사)이에요.
- **CI가 확인하지 않는 곳**: 서버 관리 앱(`Hz46.Mgr`)의 빌드와 `verify:mgr`, 열쇠 PC 앱의 실행 검사는 CI에 없어요(두 앱 핵심 로직의 단위 테스트는 `Hz46.Tests`로 돌아요). 이 앱들을 바꿨다면 Windows PC에서 직접 빌드하고, 그러지 못했다면 풀 리퀘스트에 적어 주세요. x86_64 Windows PC와 macOS에서 도는 작업도 없으니, 막히는 곳이 있으면 이슈로 알려 주세요.
- **Windows에서만 되는 것**: WinUI 앱, 서버 관리 앱, 열쇠 PC 앱의 빌드와 `verify:winui`, `verify:mgr`, `package:windows`, `package:keypc`. `verify:winui`와 `package:windows`는 그 PC의 아키텍처로 빌드해요(x86_64 PC에서는 `win-x64`와 x64 zip).
- **Windows 서버 zip**: CI가 아니라 Windows PC에서 만들어요. 릴리스용 x64 zip은 `npm run package:windows:x64`예요([Windows 서버 운영](operations/windows.md)).
- **Linux 빌드가 필요한 Windows PC**: WSL2를 써요. 툴체인 설치, 정적 musl 바이너리, `cargo-mutants` 변이 테스트는 [`scripts/wsl/README.md`](../scripts/wsl/README.md)에 있어요(x86_64와 arm64 모두).

### Windows의 툴체인

이 프로젝트는 Windows에서 MSVC(Visual Studio)가 필요 없어요.

- **Windows 앱 세 개(WinUI 3)**: C#이라 .NET SDK만으로 빌드하고 게시해요. C 컴파일러가 필요 없어요(Native AOT는 쓰지 않아요).
- **Rust 워크스페이스**: C 코드를 품은 크레이트(`ring`, SQLite)가 있어서 C 툴체인이 필요해요. llvm-mingw를 써요.

| | llvm-mingw (프로젝트가 쓰는 것) | MSVC (CI가 확인하지 않음) |
| :--- | :--- | :--- |
| Rust 타깃 | `*-pc-windows-gnullvm` (Tier 2, Rust 1.91 이상) | `*-pc-windows-msvc` (Tier 1) |
| 필요한 것 | [llvm-mingw](https://github.com/mstorsjo/llvm-mingw/releases)를 PATH에 두고 이 타깃의 Rust 툴체인을 설치해요 | Visual Studio Build Tools의 C++ 도구와 Windows SDK. Arm64에서는 clang도 필요해요(`ring`이 Windows on Arm에서는 C 코드를 clang으로만 빌드해요) |
| 실행 파일 | Windows 기본 DLL만 불러요 | Visual C++ 런타임(`VCRUNTIME140.dll`)을 불러요 |
| 쓰는 곳 | CI의 Windows 작업, 릴리스용 서버 zip(`package:windows:x64`), 열쇠 PC 키트(`package:keypc`) | 없어요. 빌드될 수는 있지만 아무도 확인하지 않아요 |

- **CI와 릴리스가 같은 툴체인이에요**: CI의 Windows 작업은 릴리스 패키지를 만드는 것과 같은 llvm-mingw 릴리스를 내려받아 SHA-256을 확인한 뒤 Rust를 빌드해요([`windows-llvm-mingw` 액션](../.github/actions/windows-llvm-mingw/action.yml)).
- **앱과 Rust 프로그램은 따로 빌드해요**: 둘은 프로세스 경계(HTTP, 자식 프로세스의 JSON 출력)로만 만나요.

## 개발 서버 실행

```bash
npm ci
npm run dev
```

브라우저에서 `http://localhost:3000/`을 열어요. API 서버는 `http://127.0.0.1:4646`에서 응답해요(`GET /api/v1/health`).

- 실행기([`start.ts`](../start.ts))는 `.env` 파일을 읽지 않아요. 현재 셸의 `HZ_*`, `DATABASE_URL`, AI 환경 변수를 그대로 전달해요(기본 바인딩 `127.0.0.1`, `--port` · `--server-port` · `--host` · `--server-bin` 옵션 지원).

| 명령 | 실행 내용 |
| :--- | :--- |
| `npm run dev` (`node start.ts --dev`) | `hz-server`(디버그 바이너리 또는 `cargo run`) + `next dev` |
| `npm start` (`node start.ts`) | 릴리스 `hz-server` + standalone Next.js (`npm run build:server`, `npm run build:web` 선행) |
| `npm run start:embedded` (`node start.ts --embedded`) | 정적 웹 UI를 내장한 단일 `hz-server` (`npm run build:web:export`, `cargo build --release -p hz-server --features embed-web --target-dir target/embed-web` 선행) |
| `node start.ts --verify` | `scripts/verify_backend.ts` 실행(추가 인자 그대로 전달) |

## 개발용 운영진 계정과 데모 데이터

`HZ_ENV`가 비어 있거나 `development`이면 내장 SQLite(`./data/46hz.db`)로 동작하고, `/admin`용 개발 계정이 자동으로 생겨요. `/admin`에서 아래 공개 로그인 단어를 입력하면 바로 들어갈 수 있어요. 개발 계정은 인증 앱 번호를 묻지 않고 스스로 잠기지도 않아요. 그 화면을 보려면 `/admin/staff`에서 새 계정을 만들어 로그인하세요([운영진 계정과 로그인](operations/staff.md)).

- `admin`: `local dev admin`
- `moderator`: `local dev moderator` (검토와 14~17세 상담 화면 `/admin/counsel` 모두 열려요)

알아 둘 점이에요.

- 개발 서버는 이 단어를 만료시키지 않고 시작할 때마다 다시 살려 둬요.
- 공개된 단어이므로 `HZ_ENV=production`으로 시작하면 서버가 이 계정들을 자동으로 비활성화하고 단어를 지워요.

데모 편지와 편지함 열쇠를 채우려면 아래 명령을 실행하세요. 기존 데이터를 모두 지우고 데모 편지함 열쇠를 출력해요. 운영 환경에서는 `HZ_ALLOW_SEED=1` 없이 실행되지 않아요.

```bash
cargo run -p hz-server -- seed-demo
```

## 계약과 생성 파일

```powershell
npm run doctor                 # 필수·선택 도구 버전 점검 (변경 없음, 에이전트용 JSON은 -- --json)
npm run contracts              # hz-server OpenAPI 내보내기 + 전체 생성 파일 갱신
npm run codegen                # shared/ 검증 및 웹·MAUI·WinUI 생성 파일 재작성
npm run codegen:check          # 쓰기 없이 계약 최신 여부 검사
npm run tokens:m3              # 브랜드 기준색으로 Android Material 3 색 역할 재계산
```

사용자에게 보이는 문구는 `shared/locales/{ko_KR,en_US,zh_CN}.json` 세 파일에만 적고 `npm run codegen`을 실행하세요(`GENERATED` 머리말이 있는 파일은 직접 수정하지 않아요). 세부 규칙은 [`shared/README.md`](../shared/README.md)를 참고하세요.

## 검증 게이트

```powershell
npm run gate:changed                         # 아직 커밋하지 않은 변경에 해당하는 게이트만 실행 (-- --list로 미리 보기)
npm run gate:changed -- --since origin/main  # 이미 커밋했다면: origin/main 뒤의 커밋과 작업 트리의 변경을 함께 봐요
npm run gate:all                             # 전체 26개 게이트를 순서대로 실행 (Windows 전용 게이트가 있어서 Windows PC에서만 모두 통과해요)
npm test                                     # 단위 수준 전체 테스트 (codegen:check, contracts, launcher, scripts, rust, web, native)
```

커밋을 마친 뒤에 `--since` 없이 돌리면 볼 변경이 없어서 아무 게이트도 돌지 않아요. 쓰는 운영체제에서 돌릴 수 없는 게이트는 풀 리퀘스트의 CI가 맡아요(CI에 없는 것은 [플랫폼별 준비](#플랫폼별-준비)에 적었어요).

영역별로 직접 실행할 수 있는 주요 게이트예요.

- **Rust**: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo clippy -p hz-server --all-targets --features embed-web --locked -- -D warnings`, `cargo test --workspace --locked`
  - PostgreSQL 테스트를 함께 돌릴 때는 일회용 DB로 `HZ_TEST_DATABASE_URL`을 지정해요. `hz-server transfer`의 실제 복사 시험은 이 값이 있을 때만 돌아요. `hz-unseal` 시험도 들어 있어요.
  - `hz-seal`이나 `hz-unseal`을 바꾸면 OpenSSL 3.5+ 비상 경로 시험도 WSL2나 Linux에서 돌려요: `HZ_TEST_OPENSSL=/usr/bin/openssl cargo test -p hz-unseal --test openssl_fallback` (OpenSSL 3.5 이상)
- **웹**: `npm run lint`, `npm run test:web`, `npm run build:web`, `npm run build:web:export`
- **네이티브**: `npm run test:native` (`test:maui` 별칭), `dotnet test apps/native/tests -c Release`, `dotnet build apps/native/Hz46.Maui.sln -c Release`, `dotnet build apps/native/Hz46.WinUI.sln -c Release -p:Platform=ARM64` (`-p:Platform=x64` 포함)
  - 서버 관리 앱은 `dotnet build apps/native/Hz46.Mgr.sln -c Release -p:Platform=ARM64` (`-p:Platform=x64` 포함)
  - 열쇠 PC 앱은 `dotnet build apps/native/Hz46.Unseal.sln -c Release -p:Platform=ARM64` (`-p:Platform=x64` 포함)
- **종단 간 검증**: `npm run verify:backend`, `npm run verify:web` (`-- --embedded` 포함), `npm run verify:maui`, `npm run verify:winui`, `npm run verify:mgr` (서버 관리 앱, 로그인한 데스크톱 세션에서)

## PostgreSQL 시험

기본 저장소는 내장 SQLite라서 PostgreSQL 없이도 개발할 수 있어요. 저장소, 스케줄러, 서버 코드를 바꿨다면 PostgreSQL에서도 돌려요.

- 일회용 데이터베이스의 주소를 `HZ_TEST_DATABASE_URL`에 줘요. 예: `postgres://<역할>:<암호>@localhost:5432/hz46_test`
- 이 값이 없으면 PostgreSQL 쪽 시험은 "skipped"를 출력하고 통과해요.

## CI와 절차 스킬

- **CI 워크플로**: [`ci.yml`](../.github/workflows/ci.yml), [`maui-windows-arm64.yml`](../.github/workflows/maui-windows-arm64.yml), [`winui-windows-arm64.yml`](../.github/workflows/winui-windows-arm64.yml), [`release.yml`](../.github/workflows/release.yml). 이 공개 저장소에서는 모두 GitHub 호스티드 러너(`ubuntu-24.04`, `windows-11-arm`)에서 실행돼요.
  - `ci.yml`은 모든 풀 리퀘스트와 `main` 푸시에서 돌아요. 마지막 작업 `CI passed`가 통과해야 풀 리퀘스트를 합칠 수 있어요.
  - Windows on Arm 워크플로 두 개는 `ci.yml`이 불러요. 네이티브 앱, `shared/`, `crates/`처럼 정해 둔 경로가 바뀌었을 때만 돌고, `CI passed`가 그 결과도 기다려요.
  - 그 경로 목록은 [`scripts/ci_changes.ts`](../scripts/ci_changes.ts)에 있어요. `node scripts/ci_changes.ts <경로>...`로 어떤 변경이 무엇을 돌리는지 볼 수 있어요.
  - `release.yml`은 `v*` 태그를 올릴 때 돌아요.
  - 바깥 기여자의 풀 리퀘스트는 유지 관리자가 승인한 뒤에 CI가 돌 수 있어요. 풀 리퀘스트를 보내는 방법은 [`CONTRIBUTING.md`](../CONTRIBUTING.md)에 있어요.
- **자체 호스팅 러너**: 공개 저장소에는 등록하지 않아요. 비공개 사본에서만 저장소 변수 `HZ_SELF_HOSTED_RUNNER` · `HZ_LINUX_RUNNER`로 써요.
- **절차 스킬 (`.agents/skills/`)**: 작업별 세부 절차는 [`46hz-windows-shell`](../.agents/skills/46hz-windows-shell/SKILL.md), [`46hz-add-migration`](../.agents/skills/46hz-add-migration/SKILL.md), [`46hz-add-api-route`](../.agents/skills/46hz-add-api-route/SKILL.md), [`46hz-add-locale-key`](../.agents/skills/46hz-add-locale-key/SKILL.md), [`46hz-release`](../.agents/skills/46hz-release/SKILL.md)를 참고하세요.

## 클라이언트 패키지

Windows 개발 환경에서 `npm run package:client`를 실행하면 `target/package/`에 자체 포함 Windows ZIP 두 개, MSIX 설치 패키지(`arm64` · `x64` `.msix`와 통합 `.msixbundle`), Android AAB·APK, 각각의 SHA-256 파일을 만들어요. 하나만 만들 때는 `package:client:winui`(포터블 ZIP), `package:client:msix`(MSIX), `package:client:android`를 써요.

- **Windows MSIX 서명**: Windows 인증서 저장소(`CurrentUser\My`, 또는 `HZ_WINDOWS_CERT_STORE=machine`으로 `LocalMachine\My` — 하드웨어 토큰·클라우드 HSM·사내/시험 인증서 공통)의 SHA-1 지문을 `HZ_WINDOWS_CERT_SHA1`에 주면 인증서 Subject DN을 매니페스트 `Publisher`에 자동 맞추고 `signtool`로 `.msix`와 `.msixbundle`에 SHA-256 서명 및 RFC 3161 타임스탬프를 적용해요(기본 타임스탬프 서버 `http://timestamp.digicert.com`, `HZ_WINDOWS_TIMESTAMP_URL=none`으로 끌 수 있어요). `HZ_MSIX_BASE_URL`(`https://`)을 함께 주면 자동 업데이트용 `46hz-client-windows.appinstaller`도 생성해요. `HZ_WINDOWS_CERT_SHA1`을 생략한 MSIX는 미서명 시험용이므로 배포하지 마세요.
- **Android 서명**: 환경 변수 `HZ_ANDROID_KEYSTORE`, `HZ_ANDROID_KEY_ALIAS`, `HZ_ANDROID_KEYSTORE_PASS`, `HZ_ANDROID_KEY_PASS`를 모두 제공할 때만 적용해요. 일부만 설정하면 중단해요. 모두 생략한 결과는 시험용이므로 배포하지 마세요.
