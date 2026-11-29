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

x86_64와 Arm64 모두에서 개발해요. 명령은 같고, 준비만 달라요.

| 개발 PC | 준비 | CI가 돌리는 것 |
| :--- | :--- | :--- |
| **Linux x86_64** | `rustup`과 Node.js. 따로 할 일이 없어요 | Rust, 웹, 공유 계약, `Hz46.Tests`, Docker 이미지, 정적 musl 바이너리 |
| **Windows x86_64** | `rustup`(기본 `x86_64-pc-windows-msvc`, Visual Studio Build Tools의 C++ 도구 필요), Node.js, .NET 11 SDK. PowerShell 7에서 실행해요. 개발 셸은 필요 없어요 | 돌리지 않아요(아래 참고) |
| **macOS** | `rustup`과 Node.js | 돌리지 않아요 |
| **Windows on Arm** | PowerShell 세션마다 개발 셸을 먼저 불러와요. 네이티브 ARM64 툴체인과 PostgreSQL 설치는 [`scripts/windows-arm64/README.md`](../scripts/windows-arm64/README.md)에 있어요 | Android 앱 빌드와 종단 검사, WinUI 앱 빌드(ARM64 · x64)와 실행 검사 |
| **Linux arm64** | `rustup`과 Node.js | Docker 이미지와 정적 musl 바이너리(크로스 빌드) |

- **Windows x86_64에서 달라지는 것**: `npm run verify:winui`는 `win-x64`로 빌드해서 띄우고, `npm run package:windows`는 x64 zip을 만들어요. `scripts/windows-arm64`의 `Enter-DevShell.ps1`과 `Install-PostgresArm64.ps1`은 Arm 전용이라 쓰지 않아요.
- **CI와 x86_64 Windows**: CI는 Linux x86_64와 Windows on Arm 러너에서 돌아요. Windows에서 MSVC 툴체인으로 빌드하는 경로와 WinUI 앱·열쇠 PC 앱의 x64 빌드는 Windows on Arm 러너가 확인해요. x86_64 Windows PC에서 직접 빌드하고 시험하는 작업은 CI에 없으니, 막히는 곳이 있으면 이슈로 알려 주세요.
- **x64 서버 zip**: CI가 아니라 Windows PC에서 만들어요. x86_64 PC에서는 `npm run package:windows`, Windows on Arm PC에서는 `npm run package:windows:x64`예요([Windows 서버 운영](operations/windows.md)).
- **Windows에서만 되는 것**: WinUI 앱, 서버 관리 앱, 열쇠 PC 앱의 빌드와 `verify:winui`, `verify:mgr`, `package:windows`, `package:keypc`.
- **Linux 빌드가 필요한 Windows PC**: WSL2를 써요. 툴체인 설치, 정적 musl 바이너리, `cargo-mutants` 변이 테스트는 [`scripts/wsl/README.md`](../scripts/wsl/README.md)에 있어요(x86_64와 arm64 모두).

## 개발 서버 실행

```powershell
# Windows on Arm에서만: 개발 셸을 먼저 불러와요
. scripts/windows-arm64/Enter-DevShell.ps1
```

```bash
npm ci
npm run dev
```

브라우저에서 `http://localhost:3000/`을 열어요. API 서버는 `http://127.0.0.1:4646`에서 응답해요(`GET /api/v1/health`).

- 운영진 패스키는 IP 주소에서 쓸 수 없어요. `http://127.0.0.1:3000`이 아니라 `localhost`로 열어요.
- 실행기([`start.ts`](../start.ts))는 `.env` 파일을 읽지 않아요. 현재 셸의 `HZ_*`, `DATABASE_URL`, AI 환경 변수를 그대로 전달해요(기본 바인딩 `127.0.0.1`, `--port` · `--server-port` · `--host` · `--server-bin` 옵션 지원).

| 명령 | 실행 내용 |
| :--- | :--- |
| `npm run dev` (`node start.ts --dev`) | `hz-server`(디버그 바이너리 또는 `cargo run`) + `next dev` |
| `npm start` (`node start.ts`) | 릴리스 `hz-server` + standalone Next.js (`npm run build:server`, `npm run build:web` 선행) |
| `npm run start:embedded` (`node start.ts --embedded`) | 정적 웹 UI를 내장한 단일 `hz-server` (`npm run build:web:export`, `cargo build --release -p hz-server --features embed-web --target-dir target/embed-web` 선행) |
| `node start.ts --verify` | `scripts/verify_backend.ts` 실행(추가 인자 그대로 전달) |

## 개발용 운영진 계정과 데모 데이터

`HZ_ENV`가 비어 있거나 `development`이면 내장 SQLite(`./data/46hz.db`)로 동작하고, `/admin`용 개발 계정이 자동으로 생겨요. 운영진은 패스키로만 로그인해요. `/admin`에서 패스키 만들기를 고르고 아래 공개 등록 단어를 입력해 이 기기에 패스키를 하나 등록한 뒤, 그 패스키로 로그인해요.

- `admin`: `local dev admin`
- `moderator`: `local dev moderator`
- `counselor`: `local dev counselor` (14~17세의 편지에 답장하는 상담가, 상담가 화면 `/admin/counsel`과 내 계정만 열려요)

알아 둘 점이에요.

- 개발 서버는 이 단어를 써도 지우지 않고 시작할 때마다 다시 살려 둬요. 단어만으로 로그인되지는 않아요.
- 개발 서버의 신뢰 당사자(RP) ID는 `localhost`이고 localhost의 어느 포트든 받아들여요(`HZ_WEBAUTHN_*`를 비워 둔 경우).
- 공개된 단어이므로 `HZ_ENV=production`으로 시작하면 서버가 이 계정들을 자동으로 비활성화하고 단어와 패스키를 지워요.

데모 편지와 이전 코드를 채우려면 아래 명령을 실행하세요. 기존 데이터를 모두 지우고 데모 이전 코드를 출력해요. 운영 환경에서는 `HZ_ALLOW_SEED=1` 없이 실행되지 않아요.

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
npm run gate:changed           # 변경된 경로에 해당하는 게이트만 실행 (-- --list 미리 보기, -- --since <ref> 지정 가능)
npm run gate:all               # 전체 26개 게이트 순서대로 실행
npm test                       # 단위 수준 전체 테스트 (codegen:check, contracts, launcher, scripts, rust, web, native)
```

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
- Windows on Arm에서는 `scripts/windows-arm64/TestPostgres.ps1 init`이 역할과 데이터베이스를 만들어 줘요([`scripts/windows-arm64/README.md`](../scripts/windows-arm64/README.md)).

## CI와 절차 스킬

- **CI 워크플로**: [`ci.yml`](../.github/workflows/ci.yml), [`maui-windows-arm64.yml`](../.github/workflows/maui-windows-arm64.yml), [`winui-windows-arm64.yml`](../.github/workflows/winui-windows-arm64.yml), [`release.yml`](../.github/workflows/release.yml). 이 공개 저장소에서는 모두 GitHub 호스티드 러너에서 실행돼요.
- **자체 호스팅 러너**: 비공개 사본에서만 써요(`HZ_SELF_HOSTED_RUNNER` · `HZ_LINUX_RUNNER` 저장소 변수). 방법은 [`scripts/windows-arm64/README.md`](../scripts/windows-arm64/README.md)와 [`scripts/wsl/README.md`](../scripts/wsl/README.md)에 있어요(Linux CI 러너는 `scripts/wsl/start-ci-runner.cmd`). 공개 저장소에는 자체 호스팅 러너를 등록하지 않아요.
- **절차 스킬 (`.agents/skills/`)**: 작업별 세부 절차는 [`46hz-windows-shell`](../.agents/skills/46hz-windows-shell/SKILL.md), [`46hz-add-migration`](../.agents/skills/46hz-add-migration/SKILL.md), [`46hz-add-api-route`](../.agents/skills/46hz-add-api-route/SKILL.md), [`46hz-add-locale-key`](../.agents/skills/46hz-add-locale-key/SKILL.md), [`46hz-release`](../.agents/skills/46hz-release/SKILL.md)를 참고하세요.
