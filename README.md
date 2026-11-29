# 46Hz 느린 편지함 (46Hz Letterbox)

한국어 | [简体中文](README.zh-CN.md)

**인간 중심의 온화하고 고요한 익명 정서 지지 슬로우 레터박스**

[![CI](https://github.com/46HzLtd/46Hz/actions/workflows/ci.yml/badge.svg)](https://github.com/46HzLtd/46Hz/actions/workflows/ci.yml)
[![License: AGPL-3.0-or-later](https://img.shields.io/badge/license-AGPL--3.0--or--later-blue.svg)](LICENSE)

## 무엇인가

46Hz(슈만 공명의 7차 모드 약 45.9Hz에서 이름을 따왔어요)는 계정 없이 기기 세션과 `46HZ-XXXX-XXXX` 이전 코드만으로 마음을 나누는 익명 정서 지지 슬로우 레터박스예요. 사람이 비공개로 편지를 쓰면 AI 미들웨어가 개인정보를 지우고 위험 신호를 살핀 뒤, 모더레이터의 안전 검토와 지연 배달을 거쳐 동료가 15분 리스 안에서 정성껏 답장을 써요. 답장도 편지처럼 자동으로 개인정보를 가리고 위기·위협 신호를 살핀 뒤 모더레이터가 승인해야 전해져요. AI 공급자를 설정하지 않았거나 호출에 실패하면 추측하지 않고 모든 편지와 답장을 `SENSITIVE`로 보류해 사람이 직접 검토하며, 오프라인 PII 스크러버와 위기 스캐너는 언제나 동작해요. 편지함을 처음 만들 때는 민감정보 처리에 따로 동의를 받고, 14세 미만에게는 편지함 대신 지원 안내를 보여 줘요. 스스로 14~17세라고 고른 사람의 편지는 동료 답장함에 들어가지 않고 상담가(COUNSELOR) 운영진이 답장하며, 이 사람들은 동료의 편지에 답장하지 않아요(아래 "14~17세 상담가 답장"). 목표는 누구도 읽을 수 있는 개인정보를 남기지 않는 것이에요. 다만 법령이 요구하기 때문에 편지·답장·구절 댓글을 보낼 때의 접속 기록을 남기고, 이 기록은 대표의 오프라인 열쇠로 봉인되어 서버도 운영진도 열 수 없어요(아래 "개인정보 처리방침"). 46Hz는 의료 서비스나 진단 도구, 실시간 위기 상담 채팅이 아니며, 위기 지원 안내는 한국과 중국 대륙 번호만 제공해요.

## 빠른 시작

준비물로는 Rust stable 1.88 이상(`Cargo.toml` 기준), Node.js 24 또는 26 이상(`package.json`의 `engines.node`), npm이 필요해요. 선택 사항으로 PostgreSQL(기본 저장소는 내장 SQLite WAL), .NET 11 SDK([`global.json`](global.json) `11.0.100`, Android 앱은 `maui-android` 워크로드·JDK 21·Android SDK 필요), Docker를 준비할 수 있어요.

**개발 서버 실행**

Windows on Arm에서는 먼저 개발 셸을 불러온 뒤 실행해 주세요([`scripts/windows-arm64/README.md`](scripts/windows-arm64/README.md)). Linux와 macOS에서는 `npm ci` 후 바로 시작하면 돼요.

```powershell
# Windows on Arm (PowerShell)
. scripts/windows-arm64/Enter-DevShell.ps1
npm ci
npm run dev
```

```bash
# Linux / macOS
npm ci
npm run dev
```

실행이 끝나면 브라우저에서 `http://localhost:3000/`을 열면 되고, API 서버는 `http://127.0.0.1:4646` (`GET /api/v1/health`)에서 응답해요. 운영진 패스키는 IP 주소에서 쓸 수 없어서 `http://127.0.0.1:3000`이 아니라 `localhost`로 열어야 해요. 실행기([`start.ts`](start.ts))는 `.env` 파일을 읽지 않고 현재 셸의 `HZ_*`, `DATABASE_URL`, AI 환경 변수를 그대로 전달해요(기본 바인딩 `127.0.0.1`, `--port` · `--server-port` · `--host` · `--server-bin` 옵션 지원).

| 명령 | 실행 내용 |
| :--- | :--- |
| `npm run dev` (`node start.ts --dev`) | `hz-server`(디버그 바이너리 또는 `cargo run`) + `next dev` |
| `npm start` (`node start.ts`) | 릴리스 `hz-server` + standalone Next.js (`npm run build:server`, `npm run build:web` 선행) |
| `npm run start:embedded` (`node start.ts --embedded`) | 정적 웹 UI를 내장한 단일 `hz-server` (`npm run build:web:export`, `cargo build --release -p hz-server --features embed-web --target-dir target/embed-web` 선행) |
| `node start.ts --verify` | `scripts/verify_backend.ts` 실행(추가 인자 그대로 전달) |

**개발용 운영진 계정과 데모 데이터**

`HZ_ENV`가 비어 있거나 `development`이면 내장 SQLite(`./data/46hz.db`)로 동작하며 `/admin`용 개발 계정이 자동으로 생성돼요. 운영진은 패스키로만 로그인하므로, `/admin`에서 패스키 만들기를 고르고 아래 공개 등록 단어를 입력해 이 기기에 패스키를 하나 등록한 뒤 그 패스키로 로그인해요.

- `admin`: `local dev admin`
- `moderator`: `local dev moderator`
- `counselor`: `local dev counselor` (14~17세의 편지에 답장하는 상담가, 상담가 화면 `/admin/counsel`과 내 계정만 열려요)

개발 서버는 이 단어를 써도 지우지 않고 시작할 때마다 다시 살려 두지만, 단어만으로 로그인되지는 않아요. 개발 서버의 신뢰 당사자(RP) ID는 `localhost`이고 localhost의 어느 포트든 받아들여요(`HZ_WEBAUTHN_*`를 비워 둔 경우). 공개된 단어이므로 `HZ_ENV=production`으로 시작하면 서버가 이 계정들을 자동으로 비활성화하고 단어와 패스키를 지워요. 데모 편지와 이전 코드를 채우려면 아래 명령을 실행하세요(기존 데이터를 모두 지우고 데모 이전 코드를 출력해요. 운영 환경에서는 `HZ_ALLOW_SEED=1` 없이 실행되지 않아요).

```bash
cargo run -p hz-server -- seed-demo
```

## 구조

모든 데이터와 비즈니스 로직은 Rust가 담당하며, 웹과 네이티브 앱은 데이터베이스 드라이버나 SQL 없이 `hz-server`의 REST + SSE API(`/api/v1/*`)만 호출해요. 크레이트 간 의존성은 아래 방향으로만 흐르고, 다른 크레이트가 `hz-server`를 가져오지 않아요.

| 영역 | 경로 | 역할 |
| :--- | :--- | :--- |
| **Rust 크레이트** | `crates/hz-core` | 도메인 모델, 계층형 실시간 설정(`settings.toml`), 이메일·비밀번호 없는 자격 증명(이전 코드 다이제스트), 공명·리스 규칙 |
| | `crates/hz-storage` | `StorageEngine` 트레이트(내장 SQLite WAL · PostgreSQL), 양쪽 엔진 SQL 마이그레이션(`migrations/`) |
| | `crates/hz-ai` | Gemini(Interactions API) · OpenAI 호환 전송, 오프라인 PII 스크러버와 위기 스캐너 |
| | `crates/hz-scheduler` | 지연 배달, 답장 리스 만료, 등급별 출처 기록·봉인 보관 사본·세션·폐기 토큰 정리(보존 요청이 걸린 것은 건너뜀), 기한이 지난 보존 요청 종료 |
| | `crates/hz-server` | `axum` REST + SSE API, 운영진 인증, 레이트 리밋, MCP 엔드포인트(`/api/v1/mcp`), OpenAPI 생성, 선택형 내장 웹 UI(`embed-web`) |
| | `crates/hz-indexer` | 네이티브 클라이언트용 Ed25519 서명 서버 디렉터리(사용자 데이터 비저장, [`crates/hz-indexer/README.md`](crates/hz-indexer/README.md)) |
| | `crates/hz-platform` | OS 연동(비공개 파일/폴더 권한, 환경 파일, 일별 로그 파일, Windows 서비스 호스트) |
| | `crates/hz-seal` | 출처·삭제 사본·제공 묶음 봉인의 쓰는 쪽(서버 서명 + 대표의 순수 양자 내성 v4 공개 열쇠로 암호화), 공개 키·서버 서명·묶음 검사. 봉인을 열지는 않아요 ([`crates/hz-seal/README.md`](crates/hz-seal/README.md)) |
| | `crates/hz-unseal` | 대표의 오프라인 열쇠 PC 전용 통합 봉인 해제 도구 `hz-unseal`: 봉인 열쇠를 만들고 봉인값과 묶음을 메모리에서 열어 확인해요. 바이너리 전용이라 어떤 크레이트도 의존하지 않고, 서버 zip·컨테이너 이미지·Linux tarball에 들어가지 않으며 열쇠 PC 키트로만 나가요 ([`crates/hz-unseal/README.md`](crates/hz-unseal/README.md)) |
| **웹 앱** | `apps/web` | Next.js 순수 프런트엔드(standalone 프록시 또는 `embed-web`용 정적 export `apps/web/out`) |
| **네이티브 앱** | `apps/native/core` | `Hz46.Core`: 공용 API/SSE 클라이언트, 디렉터리 클라이언트, SQLCipher 소장함, 오프라인 위기 지원, 로캘, 뷰 모델 |
| | `apps/native/tests` | `Hz46.Tests`: `Hz46.Core` 단위 및 종단 간 테스트, 서버 관리 앱 핵심(`Hz46.Mgr.Core`) 단위 테스트(`Manager/`), 열쇠 PC 앱 핵심(`Hz46.Unseal.Core`) 단위·통합 테스트(`Unseal/`) |
| | `apps/native/maui` | `Hz46.Maui` ([`Hz46.Maui.sln`](apps/native/Hz46.Maui.sln)): .NET MAUI Android 앱(Windows 헤드 없음; iOS/Mac Catalyst는 macOS 전용) |
| | `apps/native/winui` | `Hz46.WinUI` ([`Hz46.WinUI.sln`](apps/native/Hz46.WinUI.sln)): 네이티브 WinUI 3 Windows 앱(`win-arm64` · `win-x64`) |
| | `apps/native/mgr` | `Hz46.Mgr` ([`Hz46.Mgr.sln`](apps/native/Hz46.Mgr.sln)): 서버 PC용 WinUI 3 서버 관리 앱 `Hz46.Mgr.exe`(영어 화면, 관리자 권한). 로직은 `Core/`(`Hz46.Mgr.Core`)에 있고 `hz-server` · `hz-indexer`의 `--json` 명령만 불러요(아래 "서버 관리 앱") |
| | `apps/native/unseal` | `Hz46.Unseal` ([`Hz46.Unseal.sln`](apps/native/Hz46.Unseal.sln)): 대표의 오프라인 열쇠 PC용 WinUI 3 앱 `Hz46.Unseal.exe`(한국어 우선, `win-arm64` · `win-x64`). 열쇠 만들기, 복원 연습, 묶음 열기를 안내하고 키트의 `hz-unseal --json`만 불러요. 네트워크 코드가 없어요(아래 "열쇠 PC 앱과 키트") |
| **공유 계약** | `shared/` | 로캘(`locales/`), 디자인 토큰(`tokens/`), OpenAPI 및 호환 기준선(`openapi/`), 픽스처(`fixtures/`) — [`shared/README.md`](shared/README.md) |

## 운영 배포

### 필수 및 주요 환경 변수

설정은 기본값 → [`settings.toml`](settings.toml) → `.settings.override.json` → 데이터베이스 `system_settings` 행(`/admin/settings`에서 편집) 순서로 덮어쓰며, 비밀 값은 환경 변수로만 넣어요. 전체 설명과 기본값은 [`.env.example`](.env.example)과 Windows 서비스용 [`hz-server.env.example`](hz-server.env.example)에 있어요.

- **운영 모드 필수 변수 (`HZ_ENV=production`)** — 누락되거나 기준보다 짧으면 시작을 거부하고, 운영 모드로 시작하면 개발용 운영진 계정을 비활성화해요.
  - `HZ_SESSION_SECRET`: 32바이트 이상 무작위 비밀 값(운영진 토큰과 패스키 챌린지 서명, 등록 단어 PBKDF2 다이제스트 키). 바꾸면 모든 운영진 세션과 아직 쓰지 않은 등록 단어만 무효가 되고, 등록한 패스키는 공개 열쇠라서 그대로 쓸 수 있어요. 단어를 쓰지 못한 계정만 `hz-server staff reset <아이디>`로 다시 발급하면 돼요.
  - `HZ_WEBAUTHN_RP_ID`, `HZ_WEBAUTHN_ORIGINS`: 운영진 패스키의 신뢰 당사자. RP ID는 운영진이 콘솔을 여는 도메인(예: `zetin.46hz.kr`, 점이 있는 도메인, `localhost`나 IP 주소는 안 돼요)이고, 출처는 그 도메인이나 하위 도메인의 `https://` 주소를 쉼표로 이어 써요(예: `https://zetin.46hz.kr`). 모든 패스키가 RP ID에 묶이므로 나중에 바꾸면 모든 계정을 초기화해야 해요.
  - `HZ_MIGRATION_CODE_PEPPER`: 32바이트 이상 무작위 값(`46HZ-XXXX-XXXX` 이전 코드 HMAC-SHA256 다이제스트 키; DB에 저장하지 않으며 바꾸면 기존 이전 코드가 모두 무효가 돼요).
  - `HZ_SEAL_SIGNING_KEY`, `HZ_SEAL_PUBLIC_KEYS`: 출처 봉인 열쇠 파일 경로(공개 열쇠 1~2개는 `;`로 구분). 대표 공개 열쇠는 열쇠 PC의 `hz-unseal`이 만든 `public.asc`이고, 고전(재설정 전) 열쇠는 거부해요.
- **저장소·네트워크·프록시·보안**:
  - 저장소: `HZ_DB_ENGINE`(`embedded` 또는 `postgres`), `HZ_DATABASE_PATH`, `DATABASE_URL` (Compose에서는 `POSTGRES_PASSWORD`, `POSTGRES_USER`, `POSTGRES_DB`, `POSTGRES_IMAGE`를 써서 조합하므로 `POSTGRES_PASSWORD`는 URL-safe 문자만 쓰세요). 내장 SQLite로 운영하던 서버를 PostgreSQL로 바꿀 때는 `HZ_DB_ENGINE`만 바꾸지 않아요(빈 데이터베이스로 시작해요). 먼저 아래 "PostgreSQL로 옮기기"의 `hz-server transfer`로 옮겨요.
  - 서버·쿠키·프록시: `HZ_BIND`, `HZ_SERVER_ID`, `HZ_COOKIE_SECURE`(HTTPS 뒤에서는 `true`), `HZ_CORS_ORIGINS`, `HZ_CLIENT_IP_HEADER`(`x-forwarded-for` | `cf-connecting-ip` | `x-real-ip` | `none`), `HZ_CLIENT_PORT_HEADER`(예: `x-hz-client-port`, 해당 헤더를 덮어쓰는 프록시 뒤에서만 설정), `HZ_SERVER_IP_HEADER` · `HZ_SERVER_PORT_HEADER`(예: `x-hz-server-ip`, `x-hz-server-port`, 프록시가 접속을 받은 주소와 포트이며 마찬가지로 덮어쓰는 프록시 뒤에서만 설정), `HZ_HTTP_PROTO_HEADER` · `HZ_TLS_VERSION_HEADER` · `HZ_TLS_CIPHER_HEADER` · `HZ_TLS_ECH_HEADER` · `HZ_TLS_GROUP_HEADER`(예: `x-hz-http-proto`, `x-hz-tls-version`, `x-hz-tls-cipher`, `x-hz-tls-ech`, `x-hz-tls-group`, `/diagnosis` 연결 진단 화면 표시 전용으로 마찬가지로 덮어쓰는 프록시 뒤에서만 설정, 키 교환 방식은 46Hz용 Caddy 모듈 필요), `HZ_TRUSTED_PROXIES`(기본 `127.0.0.0/8,::1`, 운영에서 `/0` 거부)
  - 설정 암호화·MCP·로그·시드·ASN: `HZ_SETTINGS_ENCRYPTION_KEY`(32바이트 base64, 없으면 `/admin/settings`의 AI 키가 메모리에만 보관돼요), `HZ_MCP_TOKEN`(운영 시 32자 이상), `HZ_MCP_ALLOW_LOOPBACK`(운영 기본 `false`), `HZ_SETTINGS_PATH`, `HZ_SETTINGS_OVERRIDE_PATH`, `HZ_ASN_DATA_PATH`(선택, 기본 `data/ip2asn-combined.tsv`, 비밀 아님, `/diagnosis` 자기 반향 전용), `HZ_TIMEZONE`, `HZ_LOG_FORMAT`, `HZ_LOG_DIR`, `HZ_LOG_RETENTION_DAYS`, `HZ_ALLOW_SEED`
  - 선택 기능(AI): `AI_PROVIDER`(`gemini` | `openai`), `GEMINI_API_KEY`, `GEMINI_MODEL`, `OPENAI_API_KEY`, `OPENAI_BASE_URL`, `OPENAI_MODEL`
  - 웹/Compose 보조: `HZ_SERVER_URL`, `NEXT_PUBLIC_API_BASE_URL`, `NEXT_PUBLIC_APP_URL`, `NEXT_BUILD_MODE`, `HZ_PUBLISH_ADDR`, `HZ_PORT`, `PORT`, `HZ_INDEXER_PORT`, `HZ_INDEXER_CONFIG_DIR`, `HZ_SEAL_KEYS_DIR`
- 예전 `ADMIN_PASSCODE`, `MODERATOR_PASSCODE`는 폐기되어 경고만 남기고 무시되니 환경 파일에서 지워 주세요. 없어진 UDP 출처 확인의 `HZ_ORIGIN_PROBE_BIND`, `HZ_ORIGIN_PROBE_HOST`는 이제 모르는 변수라서 서버를 멈추지는 않고 `UNKNOWN_VARIABLE` 경고만 남겨요. 새 `hz-server`의 `config set`은 모르는 변수를 받지 않으니, 올리기 전에 지금 쓰는 `hz-server.exe`의 `config set --stdin`(`{"HZ_ORIGIN_PROBE_BIND": null, "HZ_ORIGIN_PROBE_HOST": null}`)으로 지우고 그 UDP 방화벽 규칙도 지워요.

### 첫 관리자와 패스키 등록

운영 서버는 계정 없이 시작하므로 서버 콘솔에서 첫 관리자를 만들어야 해요. 명령은 **세 개의 영어 등록 단어**를 한 번만 출력해요. 단어는 로그인용이 아니라 그 계정의 첫 패스키를 등록하는 데 한 번만 쓰여요.

```bash
# 직접 실행 시
hz-server staff add <아이디> --role admin --name "<표시 이름>"

# Docker Compose (이미지에 셸이 없어 바이너리를 직접 호출해요)
docker compose exec hz-server hz-server staff add <아이디> --role admin --name "<표시 이름>"
# 단독 컨테이너: docker exec <컨테이너> hz-server staff add <아이디> --role admin --name "<표시 이름>"
```

```powershell
# Windows 서비스 (관리자 권한 PowerShell)
.\hz-server.exe staff add <아이디> --role admin --name "<표시 이름>" --env-file C:\46Hz\hz-server.env
```

단어를 받은 사람은 자기 기기에서 `https://<도메인>/admin`을 열고 패스키 만들기를 골라 단어를 입력해요. 서버 PC의 `http://127.0.0.1:4646/admin`에서는 패스키를 만들 수 없어요(IP 주소는 신뢰 당사자가 될 수 없어요). 패스키가 등록되면 단어는 바로 지워지고, 그 뒤로는 아이디 없이 **패스키 하나로만** 로그인해요(지문, 얼굴, PIN 같은 사용자 확인 필수, 동기화 패스키 허용, ES256 · EdDSA · RS256). 단어는 실시간 설정 `[staff] enrollment_days`(기본 7일, 1~30일) 안에만 쓸 수 있어요.

- **패스키 더 추가하기**: 로그인한 상태에서 `/admin/account`에서 추가해요. 같은 의식 안에서 기존 패스키로 한 번 더 확인해야 하고, 추가해도 세션은 끊기지 않아요. 예비 기기에 두 번째 패스키를 등록해 두기를 권해요(계정당 최대 `[staff] passkeys_max`, 기본 10개).
- **이름 바꾸기와 지우기**: 본인은 자기 패스키 이름을 바꾸거나 지울 수 있지만 마지막 하나는 지울 수 없어요. 지우면 그 계정의 다른 세션이 모두 끝나요.
- **잃어버렸을 때**: 다른 관리자가 `/admin/staff`에서 패스키 하나를 지우거나 계정을 초기화해요. 초기화하면 모든 패스키가 지워지고 새 등록 단어가 나오며, 그 계정의 세션이 모두 끝나요. 서버 콘솔에서는 `hz-server staff reset <아이디>`로 같은 일을 해요.
- **저장하는 것**: 패스키는 공개 열쇠, 자격 증명 ID, 서명 카운터, 별칭, 만든 때와 마지막 사용 때만 저장해요(기기 모델이나 transports는 저장하지 않아요). 생체 정보는 기기 밖으로 나가지 않아요. 등록 단어는 `HZ_SESSION_SECRET`으로 키를 건 PBKDF2 다이제스트로만 남아요.

인증 앱(OTP)과 계정 잠금은 없어졌어요. 틀린 단어는 어느 계정에도 세지 않고 접속 주소마다 `[security.admin_login]` 한도로만 막아요(패스키 로그인, 등록 옵션과 완료, 패스키 추가를 세고, 로그인과 패스키 추가의 옵션 요청만 세지 않아요). MCP와 스크립트용 운영진 권한은 지금처럼 `HZ_MCP_TOKEN`이에요. 추가 계정 관리는 `/admin/staff`에서, 콘솔 관리는 `hz-server staff list | disable <아이디> | enable <아이디> | reset <아이디> | representative <아이디> [--clear]`를 사용하세요(`representative`는 아래 "수사기관 요청과 제공 대장").

- **역할**: `staff add`의 `--role admin | moderator | counselor`(웹 콘솔 `/admin/staff`의 역할 선택도 같아요). ADMIN은 모든 화면, MODERATOR는 편지·답장 검토와 신고·검토 기록·컴플라이언스·대시보드, COUNSELOR는 상담가 화면(`/admin/counsel`)과 내 계정만 열 수 있어요. 상담가가 다른 관리 경로를 부르면 `403 FORBIDDEN`이고 MCP도 거절돼요(`-32003`). ADMIN이 아닌 역할로 바꾸면 대표 표시는 함께 떨어져요.

```bash
hz-server staff add <아이디> --role counselor --name "<표시 이름>"
```

네이티브 앱(Android, Windows)에는 운영진 로그인이 없고, 설정 화면에서 브라우저로 `{서버 주소}/admin`을 열어요.

### 출처 봉인 열쇠 (`hz-seal` / `hz-unseal`)

편지를 확정하거나 답장, 구절 코멘트를 제출할 때마다 출처 기록 하나를 같은 트랜잭션에 남겨요. 그때 모은 접속 정보는 서버의 순수 양자 내성 도장 열쇠(FIPS 204 `ML-DSA-87`)로 서명한 뒤 대표의 순수 양자 내성 공개 열쇠(FIPS 203 `ML-KEM-1024` + FIPS 205 `SLH-DSA-SHAKE-256s`)로 봉인해요. 서버에는 대표의 비밀 열쇠를 절대 두지 않으며, 서버는 봉인을 열 수 없어요. 여는 일은 대표의 오프라인 열쇠 PC에서 `hz-unseal`(열쇠 PC 앱 `Hz46.Unseal`)로만 해요(아래 "열쇠 PC 앱과 키트").

- **순수 양자 내성 v4 열쇠만 받아요 (고전 비대칭 암호 0%)**: 대표 공개 열쇠는 `46hz-seal-pubkey-v4` 형식 하나뿐이에요. 해시 기반 `SLH-DSA-SHAKE-256s` 루트 키가 `ML-KEM-1024` 암호화 키의 결합과 폐기를 서명하고, 열쇠 PC에서 `hz-unseal generate`가 만들어요. 고전·혼합 OpenPGP 열쇠가 하나라도 섞이면 서버가 시작하지 않고 `config check`도 거부해요. 봉인 봉투(`46hz-seal-v4`)는 `ML-KEM-1024` + `HKDF-SHA-512` + `AES-256-GCM`(전체 헤더 AAD)이고 그 안에 서버의 `ML-DSA-87` 서명이 들어 있어요. `ml-kem =0.3.4`, `ml-dsa =0.1.2`, `slh-dsa =0.2.0-rc.5`에 고정하며, OpenPGP(`pgp`)와 GnuPG는 완전히 제거했어요.
- **봉인 안에만 있는 것** (형식 `46hz-origin-v4`): 접속 주소와 출발 포트, User-Agent, 클라이언트가 알린 기기 모델과 OS, 요청이 도착한 서버 주소와 포트. 평문 테이블이나 로그, API 응답에는 남기지 않아요.
  - **좁은 자기 반향 예외 (`/diagnosis`, 2026-11-21 결정)**: 이용자가 직접 `/diagnosis`("내 연결 진단")를 열었을 때(`GET /api/v1/diagnosis`)만 이번 요청이 실어 보낸 연결 정보(IP·출발 포트·주소 패밀리·오프라인 ASN·도착 서버 주소/포트·HTTP 프로토콜·TLS 버전/암호/키 교환 방식/ECH·User-Agent·기기 정보·봉인 열쇠 준비 상태·로그인 시 편지함 요약)를 요청자 본인 화면에만 그대로 되돌려 보여 줘요(`Cache-Control: no-store`). 저장·봉인·로그 기록·직원 열람은 하지 않고, 이미 저장된 봉인 기록을 여는 기능도 여전히 없어요.
- **운영진이 보는 것**: 수집 시각, 클라이언트 종류(`web` · `maui` · `winui` · `other`), OS 계열(`android` · `ios` · `windows` · `macos` · `linux` · `chromeos` · `other`, 클라이언트가 스스로 알린 값이고 모르면 비어 있어요), 봉인 상태뿐이에요. 통신망(ASN)은 저장하지도 보여 주지도 않아요.
- **오프라인 ASN 표 (`/diagnosis` 전용, 선택)**: `HZ_ASN_DATA_PATH`의 표는 `/diagnosis`에서 방문자에게 지금 연결의 통신망 번호·이름을 보여 줄 때만 찾아봐요. 출처 기록에는 저장하지 않으며, 스키마 15 마이그레이션이 예전에 저장된 `origin_records.asn`·`asn_name` 값을 비운 뒤 두 열을 지웠어요(PostgreSQL은 업그레이드 뒤 `VACUUM FULL origin_records`, [`CHECKLIST.md`](deploy/windows/CHECKLIST.md) 10절). [`scripts/windows/Update-AsnData.ps1`](scripts/windows/Update-AsnData.ps1)로 `iptoasn.com`의 5열 TSV를 내려받아 줄 수·형식을 검증한 뒤 이름 바꾸기로 원자적 교체해요(데이터 파일은 저장소나 릴리스 zip에 넣지 않아요). 파일이 바뀌면 서버가 다시 읽고, 표의 국가 코드는 버려요. 표가 없으면 `/diagnosis`의 통신망이 "알 수 없음"으로 나오고, 편지·답장·코멘트 접수는 정상 동작해요.
- **도착 주소와 포트·연결 진단 헤더**: 프록시 없이 직접 받는 서버는 연결을 받은 소켓의 주소를 써요. 프록시 뒤에서는 `hz-server`가 프록시의 루프백 연결만 보기 때문에, 프록시가 덮어쓴 헤더를 `HZ_SERVER_IP_HEADER`, `HZ_SERVER_PORT_HEADER`로 지정해야 기록돼요([`deploy/windows/Caddyfile.example`](deploy/windows/Caddyfile.example), Caddy 2.8.0 이상). `/diagnosis` 표시 전용의 HTTP 프로토콜·TLS 버전·암호·ECH·키 교환 방식 헤더(`HZ_HTTP_PROTO_HEADER`, `HZ_TLS_VERSION_HEADER`, `HZ_TLS_CIPHER_HEADER`, `HZ_TLS_ECH_HEADER`, `HZ_TLS_GROUP_HEADER`, ECH 헤더는 Caddy 2.10.0 이상, 키 교환 방식은 아래의 46Hz용 Caddy 빌드)까지 포함해 `Caddyfile.example`에 `header_up` 여덟 줄이 있고, 지정하지 않으면 추측하지 않고 비워 둬요.
- **봉인 재설정 (스키마 17, 마이그레이션 0017)**: 이용자가 없던 때에 봉인을 한 번에 순수 양자 내성 v4 구조로 바꿨어요. 이제 쓰고 읽는 형식은 `46hz-origin-v4`, `46hz-copy-v3`, `46hz-text-v3`뿐이고, 예전 형식(`46hz-origin-v1`~`v3`, `46hz-copy-v1`~`v2`, `46hz-text-v1`~`v2`)과 고전·OpenPGP 열쇠로 봉인한 값은 어디서도 열지 않아요. 마이그레이션은 보존 요청이 걸리지 않은 재설정 전 봉인(`SEALED` 출처 기록과 봉인 사본)을 모두 지우고, 대장에서 월간 목록 보관(`MANIFEST`)과 디스크 파쇄(`DISC_SHREDDED`) 두 종류를 없애요(그런 줄이 있으면 마이그레이션이 되돌려져요). UDP 출처 확인(`udpProbe`)과 달마다 굽는 디스크도 함께 없어졌어요. 올리기 전에는 `hz-server migrate --dry-run [--env-file <경로>]`이 데이터베이스를 읽기만 하며 지울 봉인 수, 보존 요청으로 남을 수, 막는 대장 줄을 보여 줘요.
- **보관 등급과 연장(P7)**: 평범한 출처 기록(`ORDINARY`)은 `originRetentionMonths`(기본 3개월, 3~12개월)가 지나면 스케줄러가 지워요. 위기(`HIGH` · `BLOCKED`)로 판정된 편지 확정과 답장 제출, 위험도 상향, 편지·답장 거절, 답장 신고, 계정 정지 등으로 문제가 된 기록은 `TROUBLING` 등급으로 승격되어 `troublingRetentionMonths`(기본 12개월, 12~36개월) 동안 보관한 뒤 정리해요(한 번 올라간 등급은 내려가지 않으며, AI 장애 시 자동 보류되는 `SENSITIVE`만으로는 승격하지 않아요). 스태프는 `/admin/compliance`에서 출처 등급, 예정 보관 기한, 문제 기록 목록을 볼 수 있어요.
- **삭제한 문제 편지의 봉인 사본(P8)**: `TROUBLING`으로 올라간 편지(신고된 답장이 달린 편지 포함)를 작성자가 삭제하면, 원문·가공 본문·신고 사유를 서버 `ML-DSA-87` 서명 열쇠와 대표 순수 양자 내성 공개 열쇠로 봉인(`46hz-copy-v3`, 평문 미보관)해 `sealed_items`에 `troublingRetentionMonths` 동안 남긴 뒤 편지를 지워요. 작성자에게만 삭제 전 화면에서 보관 여부·보관 기한과 이의 제기 연락처(`retentionAppealContact`, 기본 비어 있으며 비어 있으면 개인정보 처리방침의 안내를 따름)를 보여 주고, 다른 답장 작성자에게는 노출하지 않아요. 사본은 열쇠 PC에서 `hz-unseal open --expect copy:<id>`로 열어 서명과 바인딩을 확인하고, 봉인 열쇠가 없는 개발 서버에서는 경고만 남긴 채 안전하게 삭제해요.

```bash
# 서버 ML-DSA-87 서명 열쇠 1회 생성 (seal-signer.public.asc는 대표의 열쇠 PC로 옮겨 서명 확인에 써요)
hz-server seal-signing-key seal-signer.asc

# 대표 공개 열쇠(열쇠 PC의 hz-unseal이 만든 public.asc)를 서버 규칙대로 읽는지 확인: 지문과 만료, 열쇠 파일 권한
# 출력된 대표 열쇠 지문(64자리 SHA-256)을 대표의 지문 카드와 맞춰요 (Windows 서비스는 --env-file C:\46Hz\hz-server.env 추가)
hz-server seal status

# 봉인 상태별 출처 기록 수(최근 24시간 · 30일 · 전체), 가장 최근 봉인 실패 시각, 보관 개월 수, 열쇠 지문과 만료일
# 읽기만 하며 기록 내용이나 ID는 출력하지 않아요
hz-server origin stats --json
```

봉인을 쓰는 쪽의 형식과 열쇠 규칙은 [`crates/hz-seal/README.md`](crates/hz-seal/README.md), 여는 쪽의 명령과 암호문구, OpenSSL 3.5+ 비상 경로는 [`crates/hz-unseal/README.md`](crates/hz-unseal/README.md)에 정리되어 있어요.

### 열쇠 PC 앱과 키트 (`Hz46.Unseal` · `hz-unseal`)

봉인을 여는 일은 인터넷과 떨어진 대표의 열쇠 PC에서만 해요. 그 PC에는 서버 프로그램 없이 열쇠 PC 키트만 둬요.

```powershell
# 개발 셸에서, 커밋한 트리로 (열쇠 PC가 arm64면 --arch arm64; 최초 1회 rustup target add x86_64-pc-windows-gnullvm 필요)
npm run package:keypc -- --arch x64
```

- **키트**: `dist/46hz-keypc-<버전>-<커밋>-<아키텍처>.zip`과 그 `.sha256`이에요. zip 하나에 `hz-unseal.exe`, 자체 포함으로 게시한 앱 폴더 `Hz46.Unseal\`(.NET과 Windows App SDK 런타임 포함)과 그것을 여는 `Hz46.Unseal.cmd`, 한국어 안내 [`GUIDE-ko.txt`](deploy/keypc/GUIDE-ko.txt), `LICENSE`, `THIRD_PARTY_NOTICES.md`, `SHA256SUMS`가 들어 있고, `hz-server` · `hz-indexer`는 들어 있지 않아요. 변경이 있는 트리는 거절하고(`--allow-dirty`면 이름이 `<커밋>-dirty`), 끝에 `hz-unseal selftest`로 시험해요. 릴리스 첨부 파일이 아니에요. zip의 SHA-256 값은 zip과 따로 열쇠 PC로 가져가 맞춰 봐요.
- **앱이 하는 일**: 시작할 때 `hz-unseal selftest`. **열쇠 만들기**(USB A의 빈 폴더, 사용자 ID, 암호문구 두 번 → `secret.asc`, OpenSSL 비상 복원 사본 `secret-openssl.pem`, `public.asc`, `revocation.asc`, `fingerprint.txt` 다섯 파일과 자체 확인 → 지문 카드 → USB B로 백업과 그 사본의 복원 연습), **연습**(아무 사본으로 견본을 봉인하고 열어 보고 비상 복원 사본까지 확인, 아무것도 쓰지 않음), **묶음 열기**(`bundle-info`로 항목마다 이 열쇠로 봉인되었는지 미리 보고, 암호문구 한 번으로 `open --bundle`). 열쇠 PC 밖으로 나가는 것은 `public.asc`와 `fingerprint.txt`뿐이에요.
- **암호문구**: 앱의 암호 칸에 입력하고, 앱은 그것을 `hz-unseal`에 표준 입력으로만 넘겨요. 명령줄 인자, 파일, 환경 변수, 로그에는 절대 들어가지 않고 앱도 저장하지 않아요. 16자 이상, 제어 문자 없음, 앞뒤 공백 없음이에요. 비밀 열쇠는 고정 Argon2id(v19, 64 MiB, t=3, p=1) + AES-256-GCM(헤더 AAD)으로 보호되고 만료가 없어요.
- **OpenSSL 3.5+ 비상 경로**: `hz-unseal`을 쓸 수 없는 비상 상황에는 표준 암호화 PKCS#8 PEM 사본 `secret-openssl.pem`을 OpenSSL 3.5 이상(`openssl pkeyutl -decap` · `-verify`)으로 독립 복호화·검증할 수 있어요. 절차는 키트 안내 6절과 [`crates/hz-unseal/README.md`](crates/hz-unseal/README.md)에 있어요.
- **경계**: `hz-unseal`은 비밀 열쇠를 받거나 풀거나 만들고 봉인을 복호화하는 46Hz의 유일한 프로그램이에요. 바이너리 전용 크레이트라 어떤 크레이트도 의존할 수 없고, [`scripts/workspace_boundaries.test.ts`](scripts/workspace_boundaries.test.ts)와 [`scripts/package_windows.test.ts`](scripts/package_windows.test.ts)가 서버 쪽 빌드(크레이트 의존성, 이미지, Linux tarball, Windows 서버 zip)에 들어가지 않는지 지켜요.

### 답장 자동 검사와 위기 알림

- **답장 자동 검사**: 답장(`POST /api/v1/replies`)은 리스를 가진 사람의 것만 받고(리스가 없으면 AI를 부르지 않아요), 쓴 글과 전해질 글을 모두 오프라인 위기 사전으로 살펴요. 위기 상담전화나 지원 기관의 이름과 번호를 알려 주는 것만으로는 위기 신호로 보지 않아요. 전해질 글은 AI에 보내거나 저장하기 전에 오프라인으로 개인정보를 가리고(글에 적힌 위기 상담전화 번호는 그대로 둬요), 쓴 글은 검토를 위해 그대로 남아요. AI를 켠 서버는 개인정보를 가린 전해질 글의 위험도도 분류해 둘 중 높은 쪽을 따르고, AI가 없거나 실패하면 `SENSITIVE`로 보류해요. 사람마다 제출 수 제한(`writeLetter` 한도)이 걸려요.
- **위험도별 처리**: `NORMAL`·`SENSITIVE`는 지금처럼 모더레이터의 승인을 기다려요. `HIGH`는 보류되어 모더레이터가 더 낮은 위험도(`NORMAL`·`SENSITIVE`)를 지정해 승인할 때만 전해지고, `BLOCKED`는 바로 거절되어 다시 승인할 수 없어요. 두 경우 모두 쓴 사람에게 지원 안내(EXIT)를 보여 주고(응답의 `routedToSupport`), 운영진에게 `moderation.alert`를 보내며, 그 답장의 출처 기록을 `TROUBLING`으로 올려요. 이 자동 승격만으로는 편지를 쓴 사람이 편지를 지울 때 봉인 사본이 남지 않아요. 모더레이터가 그 답장을 거절하거나, 편지를 쓴 사람이 신고하거나, 답장 쓴 사람이 이용 정지되면 그때부터 예전처럼 편지에도 셈해요. 모더레이터가 답장에 지정하는 위험도는 `NORMAL`·`SENSITIVE`뿐이고(그 밖은 `422 riskLevel: invalid`), 거절할 때는 검사가 매긴 위험도가 그대로 남아요. 관리자 답장 목록은 위험도(`?risk=`)로 거를 수 있어요. 이 기능으로 스키마 버전이 15가 돼요(`replies.risk_level` 열 추가, 그 전에 받은 답장은 위험도가 비어 있어요).
- **예전 앱**: `routedToSupport`를 모르는 예전 Android·Windows 앱은 위기 답장에도 보냈다고만 안내해요. 그래도 서버에서 똑같이 보류·거절되고 운영진 알림도 가요.
- **위기 알림(브라우저)**: 관리자 화면 머리나 `/admin/account`의 알림 스위치를 켜면, 위기(`HIGH`)나 위협(`BLOCKED`)으로 걸린 편지·답장의 `moderation.alert`를 브라우저 알림으로 띄워요. 알림 권한은 스위치를 누를 때만 묻고, 켠 상태는 그 브라우저에만 기억해요. 알림에는 글 내용 없이 종류와 위험도만 담기고, 누르면 그 편지나 답장의 검토 화면이 열려요. 상담가가 켜면 새로 들어온 14~17세의 편지(`counsel.letter`)를 같은 방식으로 알려 주고, 누르면 상담가 화면의 그 편지가 열려요. 관리자 탭이 열려 있을 때만(뒤에 있어도) 오며, 서버는 메일이나 푸시를 보내지 않고 서비스 워커도 없어요.

### 14~17세 상담가 답장

- **누가 해당하나요**: 편지함을 만들 때 나이 범위에서 "14~17세"(`UNDER_18`)를 고른 사람이에요. 나이 범위는 그 뒤에 바꿀 수 없어요(바꾸는 화면도 API도 아직 없어요). 프로필(`GET /api/v1/session/me` 등)의 `counselorOnly`가 `true`이고, 공개 설정(`GET /api/v1/config/public`)의 `counselorPool: true`가 이 기능이 있는 서버라는 표시예요.
- **편지**: 확정한 편지는 상담가 풀(`letters.pool = COUNSELOR`)로 가요. 안전 검사는 그대로라서 `NORMAL`·`SENSITIVE`는 `PENDING`, `HIGH`는 `ROUTED_TO_SUPPORT`(지원 안내와 `moderation.alert`), `BLOCKED`는 `REJECTED`예요. 이 편지는 동료 답장함, 답장 리스, `letter.available` 알림에 절대 나오지 않고, 어른이 리스를 잡으려 하면 `409 INELIGIBLE_LETTER`예요. 공명 확장도 없어요(`canExpand: false`, `POST /letters/{id}/expand`는 `409`).
- **동료 답장 막기**: 이 사람에게 `GET /api/v1/reply-pool`은 빈 목록과 `counselorOnly: true`를 주고, 리스 잡기·답장 맥락·답장 코치·답장 제출은 레이트 리밋·저장소·AI보다 먼저 `403 MINOR_PEER_REPLY`로 거절해요. 이 코드를 모르는 예전 Android·Windows 앱도 응답의 `message`에 담긴 그 사람 언어의 안내를 보여 줘요(진짜 막는 곳은 서버예요).
- **상담가 화면**: 상담가(그리고 ADMIN)는 `/admin/counsel`에서 대기열을 보고 답장해요. 모든 호출은 스태프 접속 기록에 남고, MODERATOR는 `403`이에요.
  - `GET /api/v1/admin/counsel/letters?state=unanswered|answered|all`: 기본은 아직 상담가가 답하지 않은 편지. `PENDING`·`APPROVED`·`ROUTED_TO_SUPPORT`인 상담가 풀 편지를 `HIGH` 먼저, 그다음 오래된 순으로 최대 200통, 가린 본문의 앞 160자만 보여 줘요.
  - `GET /api/v1/admin/counsel/letters/{id}`: 개인정보를 가린 본문과 상담가 답장만 보여 줘요. 원문, 쓴 사람의 별칭·신뢰 점수·출처 기록, 그 사람의 다른 편지는 보여 주지 않아요. 동료 풀 편지는 `404`예요.
  - `POST /api/v1/admin/counsel/replies` (`{letterId, text}`, 20~3000자): 상담가 한 사람은 편지 하나에 한 번만 답장해요(`409 ALREADY_REPLIED`). 운영진이 쓴 글이라 코치·자동 검사·가리기 없이 `APPROVED`로 저장되고 `deliveryDelaySeconds`가 지나면 편지함에 전해지며, `PENDING`이던 편지는 `APPROVED`가 돼요. 다른 답장처럼 봉인된 출처 기록 하나와 `COUNSELOR_REPLIED` 검토 기록(행위자 역할 `COUNSELOR`)이 같은 트랜잭션에 남아요.
- **받는 쪽**: 14~17세 이용자는 편지함에서 상담가의 답장을 "상담가 답장"(`fromCounselor: true`)으로 받아요. 상담가가 답장을 쓰려면 `users` 행이 필요해서 첫 답장 때 상담가 전용 행(`users.kind = COUNSELOR`)을 만들어 계정에 이어요. 이 행은 세션이 없고, 이용자 수·`/admin/users`·편지함 만료 정리·신뢰 점수 어디에도 들어가지 않아요.
- **운영진이 보는 것**: 상담가에게는 새 편지가 `counsel.letter`(`letterId`, `riskLevel`, 시각만) SSE로 가고, 상담가의 스트림에는 그 밖의 이벤트가 오지 않아요. MODERATOR는 이 이벤트를 받지 않아요. 검토 화면의 편지 목록은 기본으로 동료 풀만 보여 주고 `?pool=COUNSELOR`로 상담가 풀을 따로 볼 수 있어요(상태별 건수도 고른 풀만 세요). 대시보드의 대기 건수는 동료 풀만 세고, 따로 `counselorQueue`(답장을 기다리는 상담가 풀 편지)와 `activeCounselors`(ACTIVE 상담가 계정 수)를 보여 줘요. **ACTIVE 상담가가 없으면 14~17세의 편지는 답장 없이 기다려요.** 운영 전에 상담가 계정을 하나 이상 만들어 주세요. 관리자 답장 목록(`GET /admin/replies`)은 풀로 거르지 않아서 상담가 답장도 함께 보여요. MCP의 공명 현황은 동료 풀만 세요.
- **스키마 16 (마이그레이션 0016)**: `staff_accounts.role`과 `moderation_events.actor_role`이 `COUNSELOR`를 받아요(SQLite는 두 표를 다시 만들고 패스키와 검토 기록 순서를 그대로 옮겨요). `staff_accounts.counselor_user_id`, `users.kind`, `letters.pool` 열이 생겨요. 업그레이드하면 이미 있던 14~17세의 편지가 상담가 풀로 옮겨지고, 그 편지에 열려 있던 답장 리스는 SSE 알림 없이 끝나요(`EXPIRED`). 이미 제출된 동료 답장은 모더레이터의 결정을 기다려요.

### 스태프 접속 기록

- 모든 스태프 API 요청(`/api/v1/admin/*`), 스태프 SSE 스트림, MCP 호출은 실패 시 요청을 거절하는 방식(fail-closed)으로 누가 언제 어느 접속 주소에서 어떤 작업을 했는지 남겨요(일반 이용자 경로는 기록하지 않아요).
- 스태프 접속 기록의 접속 주소는 감사 추적을 위해 평문으로 보관되고, 보관 기간(`staffAccessLogRetentionMonths`, 기본 24개월, 24~60개월)이 지나면 스케줄러가 자동 정리해요.
- **세션이 끝난 편지함**: 편지함의 기기 세션이 모두 끝나면(만료되거나 모두 로그아웃) 스케줄러가 그 시각을 적고, `expiredMailboxLetterDays`(기본 180일, 30~730일) 동안 이전 코드로 다시 열지 않으면 그 편지함의 편지를 쓴 사람이 지울 때처럼 지워요(스키마 13의 `users.sessions_expired_at`). 안전 검토 대상이거나 보존 요청이 걸린 편지는 봉인 사본을 남길 수 있을 때만 지우고, 아니면 다음 정리로 미뤄요. 편지함 자체와 이전 코드는 남아요.
- **지운 글**: 내장 SQLite는 `secure_delete`로 지운 내용을 0으로 덮어써요. 백업 사본은 `backupRetentionDays`(기본 30일, 7~90일) 동안 남고, 처리방침이 그 기간을 알려요.
- 관리자는 `/admin/access-log`에서 계정·기간별로 조회하고 월간 점검 표시(추가 전용, 수정·삭제 불가)를 남길 수 있어요. 스태프 콘솔은 이 기록·보관 정책을 첫 진입 시 한 번 안내해요.

### 수사기관 요청과 제공 대장

- **대표 계정만 다뤄요**: 요청 접수 화면(`/admin/requests`)과 `/api/v1/admin/requests/*`는 서버 콘솔에서 대표 표시를 붙인 ADMIN 계정 하나만 쓸 수 있어요. 표시는 `hz-server staff representative <아이디>`로 붙이거나 옮기고(다른 계정의 표시는 함께 떨어져요) `--clear`로 떼며, Windows 서비스에서는 `--env-file C:\46Hz\hz-server.env`를 붙여요. 스태프 콘솔에서는 바꿀 수 없고 `hz-server staff list`의 `representative` 열과 계정 변경 이력에서 확인해요. 모더레이터, 상담가, 표시가 없는 ADMIN은 모든 경로에서 `403`을 받고, 표시를 떼면 이미 열린 세션에도 바로 적용돼요. 예전 컴플라이언스 패킷 내보내기는 대표 계정에도 계속 꺼져 있어요.
- **보존 요청**: 아무것도 열지 않고, 서류에 적힌 편지·답장·구절 댓글 또는 한 사람이 쓴 전부의 정해진 삭제만 멈춰요. 받은 날부터 `preservationHoldDays`(기본 60일, 1~90일) 동안이고 `preservationExtensionDays`(기본 30일, 1~90일)만큼 한 번 연장할 수 있으며, 기한이 지나면 스케줄러가 끝내요. 보존 중에 작성자가 지운 것은 화면에서 평소처럼 사라지고, 아무에게도 보이지 않는 봉인 사본으로 남았다가 요청이 끝나면 함께 지워져요. 보존 요청은 "내 기록"을 포함한 어떤 이용자 응답에도 나타나지 않아요.
- **제공**: 근거는 압수수색영장, 법원 허가를 받은 통신사실확인자료 제공요청(긴급 요청 뒤 허가 포함), 법원 명령, 서면 긴급 요청(「개인정보 보호법」 제18조제2항제3호)이에요. 서류에 적힌 편지·답장·구절 댓글과 항목(출처 기록, 글), 기간만 고를 수 있고, 긴급 요청은 출처 기록만 되며 글은 서버가 거절해요. 서버는 봉인을 열지 않고 봉인값 묶음(`46hz-bundle-v1`: 서버가 서명한 평문 목록과 항목마다 봉인값 하나, 글은 내보내는 순간 대표 열쇠로 봉인)을 그 자리에서 한 번만 내려주며 사본을 남기지 않아요. 요청서 스캔본은 서버에 올리지 않고 SHA-256만 적어요. 봉인 열쇠가 없는 서버는 아무것도 제공하지 못해요(`409`).
- **대장**: 보존 요청·연장·종료(만료 포함), 제공, 완료 영수증, 알림 날짜 변경이 그 일과 같은 트랜잭션에서 한 줄씩 남아요(모두 서버가 쓰는 일곱 종류이고, 손으로 남기던 월간 목록 보관과 디스크 파쇄는 스키마 17에서 없어졌어요). 줄마다 기관, 근거, 문서 번호, 스캔본 SHA-256, 대상 항목, 묶음 SHA-256, 열쇠 지문, 직원 계정, 시각이 들어가고 앞 줄의 해시를 이어받아요(해시 사슬). 두 저장 엔진 모두 트리거가 대장의 수정·삭제와 끝이 아닌 곳의 추가를 거부해요. `hz-server verify-register [--json]`이 사슬 전체를 읽기만 하며 확인하고, 끊긴 곳이 있으면 그 위치를 알리고 종료 코드 1로 끝나요. 확인되면 사슬의 끝(줄 번호와 해시)을 출력해요. 대표는 반기 집계를 낼 때마다 이 줄을 서버 밖 오프라인에 함께 보관하고, 사슬이 맞지 않으면 마지막으로 보관한 끝과 맞춰 봐요(서버 밖에 남는 대장의 유일한 기준점이에요).
- **당사자에게 알리기**: 제공 내역은 대표가 정한 날짜부터 그 사람의 "내 기록"에 기관, 근거, 제공된 항목 종류로만 보여요(문서 번호와 기록 ID는 나오지 않아요). 긴급 제공은 기본으로 `disclosureNoticeDelayDays`(기본 30일, 0~365일) 뒤부터 보이고, 다른 근거는 대표가 날짜를 정할 때까지, 비밀 유지 표시가 있는 동안은 날짜와 상관없이 가려져요.
- **오프라인 열람**: 대표는 열쇠 PC에서 열쇠 PC 앱(`Hz46.Unseal`)으로 묶음을 열어요. `hz-unseal bundle-info`가 서버 서명과 목록을 확인하고 항목마다 어느 열쇠로 봉인되었는지 보여 주고, `hz-unseal open --bundle`이 암호문구로 한 번 열쇠를 푼 뒤 모든 항목을 메모리에서 열어 서명된 목록과 맞춰 봐요. 전부 맞을 때만 확인한 기록, 제공 확인서(항목별·전체 해시, UTC와 KST 시각), 제18조제5항 요청서 초안, 수령 확인서를 써요(하나라도 틀리면 아무것도 쓰지 않아요). 다른 열쇠나 재설정 전 고전 열쇠로 봉인된 항목이 있는 묶음은 끝낼 수 없어요. 자세한 절차는 [`crates/hz-unseal/README.md`](crates/hz-unseal/README.md)에 있어요. 서명받은 수령 확인서 스캔본의 SHA-256을 화면에 넣으면 대장에 그 제공의 둘째 줄이 남아요.
- **반기 집계**: 화면과 `hz-server compliance report --half <연도>-H1|H2 [--json]`(한국 시간 기준, 또는 `--from`/`--to`)이 같은 집계(대장 종류별 줄 수, 근거별 제공 수, 항목 종류별 수, 대상자 수, 보존 요청 수)를 내요. 요청과 기록의 ID나 내용은 담지 않아요.
- 이 기능으로 스키마 버전이 11이 돼요(`preservation_holds`, `hold_items`, `disclosure_cases`, `disclosure_items`, `disclosure_register` 테이블, `staff_accounts.is_representative`, `sealed_items.hold_only` 열 추가). 스키마 17은 대장의 월간 목록 보관·디스크 파쇄 두 종류를 없애고(그 명령 `compliance manifest`와 손으로 남기던 대장 줄 화면도 없어졌어요), 보존 요청이 걸리지 않은 재설정 전 봉인을 지워요(위 "봉인 재설정").

### 가입 동의와 내 기록

- **민감정보 처리 별도 동의(P10)**: 편지함을 처음 만들 때 처리 목적, 처리 항목, 보관 기간, 동의하지 않을 권리를 보여 주고 민감정보 처리에 따로 동의를 받아요. 서버(`POST /api/v1/session/onboard`)는 동의(`sensitiveConsent: true`)와 보여 준 안내문의 버전(`consentVersion`, 로캘 키 `onboarding.consentVersion`)이 없으면 계정을 만들지 않고(`422`), 동의한 시각과 버전을 계정과 함께 저장해요. 안내문의 보관 개월 수는 `originRetentionMonths`와 `troublingRetentionMonths` 설정값을 그대로 보여 줘요. 개인정보 처리방침은 공개됐지만 동의 안내문은 아직 초안(`2026-11-draft`)이에요. 문구를 확정하면 세 로캘의 `onboarding.consentVersion`과 `hz_core::SENSITIVE_CONSENT_VERSION`을 함께 올려요(둘이 다르면 `hz-core` 테스트가 실패해요).
- **14세 미만(P10)**: 나이 범위에서 "14세 미만"을 고르면 가입 단추가 막히고 지원 안내(EXIT) 화면과 청소년 상담전화 1388을 보여 줘요. 이 화면은 서버에 연결되지 않아도 뜨고, 고른 내용은 그 기기에만 24시간 기억돼요. 서버도 `ageRange: UNDER_14` 요청을 다른 항목을 읽기 전에 `403 UNDER_14`로 거절하며, 사용자·세션·출처 기록 어느 것도 저장하지 않아요. 응답의 나이 범위는 그대로 `UNDER_18` · `ADULT` 두 값이고, `UNDER_18`(14~17세)은 위 "14~17세 상담가 답장"을 따라요.
- **내 기록(P11)**: 설정의 "내 기록"(웹 `/settings/records`, Android·Windows 앱)에서 서버가 나에 대해 보관 중인 것을 바로 확인해요(`GET /api/v1/session/records`). 동의한 날과 안내문 버전, 편지·답장·구절 댓글을 보낼 때마다 남은 출처 기록의 시각·앱 종류·OS 계열·보관 구분·보관 기한(통신망은 저장하지 않아요), 지운 문제 편지의 봉인 사본과 그 보관 기한이 보여요. 접속 주소와 포트, User-Agent, 정확한 기기 모델과 OS, 도착 주소는 "봉인 보관 중"과 기한으로만 나오고, 봉인된 값·승격 사유·다른 사람의 기록은 응답에 들어가지 않아요. 이용이 정지된 사람도 볼 수 있고, 사람마다 요청 수 제한(`writeLetter` 한도)이 걸려요. 지금 접속 중인 요청에서 서버가 무엇을 보는지는 "내 연결 진단"(`/diagnosis`)으로 바로 연결해요.
- **봉인된 항목 열람 문의와 제공 내역**: 봉인된 항목을 확인하고 싶을 때의 문의처는 삭제 사본 안내와 같은 `retentionAppealContact` 설정이고, 비어 있으면 개인정보 처리방침의 안내를 따르라고 알려 줘요. 수사기관 등에 기록을 제공한 내역은 대표가 정한 알림 날짜가 지났고 비밀 유지 표시가 없는 것만 기관, 근거, 제공된 항목 종류로 보이며, 보존 요청은 보이지 않아요(위 "수사기관 요청과 제공 대장"). 기록을 지우는 길은 기존 편지 삭제 기능으로 연결해요.
- 이 기능으로 스키마 버전이 10이 돼요(`users.sensitive_consent_at`, `users.consent_version` 열 추가). 동의 절차가 생기기 전에 만든 편지함은 "내 기록"에 동의 기록이 없다고 표시돼요.

### 개인정보 처리방침

46Hz의 목표는 누구도 읽을 수 있는 개인정보를 남기지 않는 것이에요. 접속 기록은 법령이 요구하기 때문에만 남기고, 남길 때는 봉인해요. 처리방침과 화면 문구는 이 사실을 그대로 적어요.

- **어디서 보나요**: 웹 `/privacy`(정적 export와 내장 웹 UI에서도 동작)를 누구나 읽을 수 있고, 모든 화면의 바닥글, 가입 화면, 설정에서 열려요. 문의처가 비어 있을 때는 문제 편지 삭제 안내와 "내 기록"에서도 연결돼요. Android·Windows 앱은 설정, 가입 화면, "내 기록"에서 연결된 서버의 `/privacy`를 브라우저로 열어요.
- **본문과 숫자**: 본문은 `shared/locales`의 `privacy.*` 키(한국어, 영어, 중국어)에만 있어요. 기간과 숫자는 문구에 적지 않고 `GET /api/v1/config/public`의 `privacy`(`originRetentionMonths`, `troublingRetentionMonths`, `staffAccessLogRetentionMonths`, `expiredMailboxLetterDays`, `backupRetentionDays`, `preservationHoldDays`, `preservationExtensionDays`, `disclosureNoticeDelayDays`)와 `session.cookieMaxAgeDays`에서 채워요. "국외 이전 없음"이나 "제로 PII" 같은 고정 주장은 어느 언어에도 없어요.
- **담는 내용**: 글을 보낼 때(편지 확정, 답장, 구절 댓글) 봉인해서만 보관하는 것(접속 주소와 출발 포트, User-Agent, 기기가 알린 모델과 OS, 요청이 도착한 서버 주소와 포트)과 봉인하지 않는 것(시각, 앱 종류, OS 계열, 글의 SHA-256 지문; 통신망 ASN은 `/diagnosis`에서 본인에게 보여 줄 때만 찾아보고 저장하지 않음), `/diagnosis` 자기 반향 예외(이용자가 진단 페이지를 열 때만 그 한 번의 요청이 실어 보낸 연결 정보와 로그인 시 편지함 요약을 본인에게만 되돌려 보여주며 저장·봉인·로그 기록은 하지 않고 저장된 봉인은 열지 못함), User-Agent·모델·OS는 기기가 스스로 알린 값이라는 점, 항목별 처리 근거(동의 없이 처리하는 항목은 따로 표시)와 민감정보 별도 동의, 보관 기간(평범한 기록, 문제 기록, 스태프 접속 기록, 보존 요청, 제공 대장 7년), 삭제한 문제 편지의 봉인 사본, 봉인을 여는 조건(대표만, 오프라인에서, 법원이 관여한 서류나 서면 긴급 요청이 있을 때)과 긴급 제공의 한계, AI 위탁, 권리 행사("내 기록", 삭제, 이의 제기, `/diagnosis` 연결 확인), 보호책임자, 파기, 편지와 답장을 보류하는 기준, 14세 미만, 안전 조치, 구제 기관이에요.
- **회사 정보는 실시간 설정이에요**: `/admin/settings`의 "개인정보 처리방침에 싣는 정보" 또는 [`settings.toml`](settings.toml)의 `[privacy]` 섹션에서 정해요. 모두 기본값이 비어 있고, 비어 있는 항목은 공개 설정에서 빠져 처리방침에 "아직 공개하지 않았어요"로 보여요. 앞뒤 공백은 지우고 저장해요.

| 설정 (`/admin/settings`) | `settings.toml` `[privacy]` | 값 | 처리방침에 싣는 것 |
| :--- | :--- | :--- | :--- |
| `privacyOperatorName` | `operator_name` | 0~100자 | 개인정보처리자(운영 회사) |
| `privacyOfficerName` | `officer_name` | 0~100자 | 개인정보 보호책임자(이름이나 직함) |
| `privacyContact` | `contact` | 0~200자 | 개인정보 문의처(메일, 전화번호, 주소) |
| `privacyAiProcessorName` | `ai_processor_name` | 0~200자 | 편지 원문을 위탁받는 AI 업체와 연락처 |
| `privacyAiProcessingRegion` | `ai_processing_region` | `domestic` · `overseas` · 빈 값 | AI가 글을 처리하는 곳(공개 설정에서는 `DOMESTIC` · `OVERSEAS`) |
| `privacyAiProcessingCountry` | `ai_processing_country` | 0~80자 | 국외라면 처리 국가 |
| `privacyPolicyEffectiveDate` | `policy_effective_date` | 빈 값 또는 `YYYY-MM-DD` | 시행일 |

- **AI 처리 지역**: AI 공급자에게는 편지 원문이 쓴 그대로 가고, 답장도 코치(답장 초안)와 위험 분류(개인정보를 가린 보내는 답장)를 위해 가요. 처리방침은 처리 지역 설정에 따라 국내 처리 문장, 국외 처리 문장과 국외 이전 항목(받는 자, 국가, 이전 항목, 시기와 방법, 목적, 거부 방법, 근거), 또는 "아직 공개하지 않았어요" 가운데 하나를 보여 주고, AI를 끈 서버에서는 AI 업체로 가는 정보가 없다고 적어요. 공급자(`AI_PROVIDER`)를 정하거나 바꾸면 업체 이름과 처리 지역도 함께 고쳐 주세요.
- **이의 제기**: 이의 제기 연락처는 따로 두지 않고 삭제 사본 안내와 같은 `retentionAppealContact`를 써요(비어 있으면 위 문의처로 안내해요). UDP 출처 확인과 그 문장(`privacy.udpProbeEnabled`)은 스키마 17의 봉인 재설정에서 없어졌어요. 처리방침 문구가 바뀌었으니 올린 뒤 `/admin/settings`에서 시행일(`privacyPolicyEffectiveDate`)도 새로 맞춰요.
- **감사 기록**: 회사 정보를 바꾸면 설정 변경 감사 기록(`SYSTEM_SETTINGS_UPDATED`) 끝에 `Privacy policy: updated`만 붙고, 적은 내용은 남지 않아요.
- **고친 문구와 기본값**: 홈의 세 번째 소개, 관리자 컴플라이언스 카드, 편지 쓰기와 삭제 안내, 바닥글 배지에서 "제로 PII"처럼 사실과 다른 표현을 지우고 위의 표현으로 고쳤어요. 공장 기본값 `legalBasis`와 `dataMinimizationNotice`도 같은 표현이에요. 예전에 설정을 저장한 서버는 데이터베이스의 옛 문장이 기본값보다 앞서니 `/admin/settings`에서 고쳐 주세요.
- **운영 전에 할 일**: 회사명, 보호책임자, 연락처, AI 위탁 업체와 처리 지역(국외라면 국가), 시행일을 채우고, 처리방침에 적힌 법령 조항과 구제 기관 연락처를 공개 전에 확인하세요. 이 기능은 스키마를 바꾸지 않아요(설정 항목만 늘었어요).

### Docker와 Compose

[`docker/`](docker)의 이미지 세 종(`Dockerfile.server` 기본 `server` 타깃 및 `--target api-only`, `Dockerfile.web`, `Dockerfile.indexer`)은 모두 비루트 사용자 실행, `HEALTHCHECK`, 비밀 값 미포함을 지키며 `linux/amd64` · `linux/arm64`로 크로스 컴파일돼요. [`compose.yaml`](compose.yaml)은 내장 UI를 포함한 `hz-server`와 PostgreSQL을 함께 띄우며 모든 공개 포트를 `127.0.0.1`에만 바인딩해요.

```bash
cp .env.example .env
# .env에서 HZ_ENV=production과 POSTGRES_PASSWORD, HZ_MIGRATION_CODE_PEPPER, HZ_SESSION_SECRET, HZ_WEBAUTHN_*, HZ_SEAL_* 값을 채워요
mkdir -p config/seal
docker compose up -d --build
docker compose exec hz-server hz-server staff add <아이디> --role admin --name "<표시 이름>"
```

- 대표 표시와 대장 명령도 같은 방식으로 실행해요: `docker compose exec hz-server hz-server staff representative <아이디>`, `... hz-server verify-register`, `... hz-server compliance report --half <연도>-H1|H2`.
- 백업: Compose는 PostgreSQL을 쓰므로 `hz-server backup`이 거절해요. postgres 컨테이너 안에서 `pg_dump`로 덤프를 뜬 뒤 꺼내고 컨테이너 안의 덤프는 지워요. 덤프도 데이터베이스만큼 비공개로 두고 `backupRetentionDays`(기본 30일)가 지나면 지워요. 복원은 `pg_restore`로 해요.
  ```bash
  docker compose exec postgres sh -c 'pg_dump -U "$POSTGRES_USER" -d "$POSTGRES_DB" --format=custom --file /tmp/46hz.dump'
  docker compose cp postgres:/tmp/46hz.dump ./46hz-<연-월-일>.dump
  docker compose exec postgres rm /tmp/46hz.dump
  ```
- 내장 SQLite로 돌리던 단독 컨테이너(`/data/46hz.db`)에서 옮겨 올 때: `hz-server` 서비스를 띄우기 **전에** `postgres` 서비스만 먼저 시작하고, 옛 컨테이너를 멈춘 뒤 옛 데이터 볼륨을 붙여 한 번 옮겨요(Compose는 `HZ_DB_ENGINE=postgres`로 고정이라 `--from`이 꼭 있어야 해요. 이 명령은 자기 컨테이너 안에서만 서버가 도는지 확인하니, 옛 컨테이너는 직접 멈춰야 해요). `hz-server` 서비스가 한 번이라도 그 데이터베이스로 시작했다면 서버가 넣은 줄 때문에 더 이상 비어 있지 않아서 거절해요. `.env`의 페퍼, 세션 비밀, 설정 암호화 열쇠, `HZ_WEBAUTHN_*`, 봉인 열쇠는 옛 컨테이너와 같은 값을 써요. 하는 일과 옮긴 뒤 확인은 아래 "PostgreSQL로 옮기기"에 있어요.
  ```bash
  docker compose up -d postgres
  docker compose run --rm -v <옛 데이터 볼륨>:/source hz-server transfer --from /source/46hz.db --dry-run
  docker compose run --rm -v <옛 데이터 볼륨>:/source hz-server transfer --from /source/46hz.db
  docker compose up -d
  ```
- 선택 프로필: `--profile web`(standalone Next.js 서버), `--profile indexer`(`./config/indexer`에 `indexer.toml`과 `servers.toml` 필요 — [`indexer.example.toml`](indexer.example.toml), [`servers.example.toml`](servers.example.toml) 복사).
- 외부 공개 시에는 앞단에 TLS 리버스 프록시를 두고 프록시 대역을 `HZ_TRUSTED_PROXIES`에 지정하세요(세부 설정은 [`compose.yaml`](compose.yaml) 주석 참고).
- Linux 정적 musl 바이너리(`x86_64`, `aarch64`) 빌드가 필요하면 `scripts/ci/build-linux-binaries.sh`를 실행하세요.

### Windows 서비스

Windows Server에서는 패키지를 빌드해 래퍼 없이 Windows 서비스(`NT SERVICE\<이름>` 가상 계정, LocalSystem 아님)로 등록할 수 있어요.

```powershell
# 개발 셸에서 패키지 빌드 (x64 서버용은 package:windows:x64, 최초 1회 rustup target add x86_64-pc-windows-gnullvm 필요)
npm run package:windows
# .NET SDK가 없는 PC에서 서버 관리 앱 없이 빌드
npm run package:windows -- --skip-manager
```

`target/package/46hz-<버전>-windows-<아키텍처>.zip`을 서비스 폴더(예: `C:\46Hz`)에 풀고 [`hz-server.env.example`](hz-server.env.example)을 `hz-server.env`로 복사·작성한 뒤 관리자 권한 PowerShell에서 설치하세요. 같은 일을 화면으로 하려면 zip 맨 위의 `Hz46.Mgr.cmd`로 서버 관리 앱을 열고 "First-run setup"을 따라가요(아래 "서버 관리 앱").

```powershell
cd C:\46Hz
.\hz-server.exe seal-signing-key keys\seal-signer.asc
.\hz-server.exe service install --env-file C:\46Hz\hz-server.env
Start-Service hz-server
.\hz-server.exe staff add <아이디> --role admin --name "<표시 이름>" --env-file C:\46Hz\hz-server.env
# 수사기관 요청을 받을 대표 계정 표시 (ADMIN 하나만)
.\hz-server.exe staff representative <아이디> --env-file C:\46Hz\hz-server.env
```

- `service install`은 설정과 봉인 열쇠를 먼저 검증하고 환경 파일·서명 열쇠 읽기 권한을 Administrators, SYSTEM, 서비스 계정으로 제한해요. 설치 시점에 `HZ_ASN_DATA_PATH` 파일이 있으면 서비스 읽기 권한도 함께 부여하고(기본 위치인 `data` 폴더는 서비스가 나중에 받은 파일도 읽어요. 다른 폴더에 두면 `icacls <폴더> /grant "NT SERVICE\hz-server:(OI)(RX)"`로 새 파일까지 읽게 해 주세요), `service uninstall`은 데이터와 로그를 남기고 서비스만 제거해요. Windows 릴리스 zip에는 운영 스크립트([`Update-AsnData.ps1`](scripts/windows/Update-AsnData.ps1), [`Register-AsnUpdateTask.ps1`](scripts/windows/Register-AsnUpdateTask.ps1), [`Backup-Hz46.ps1`](scripts/windows/Backup-Hz46.ps1))와 운영 점검표([`CHECKLIST.md`](deploy/windows/CHECKLIST.md))가 `hz-server.exe` 옆에 함께 들어가며, 실제 TSV 데이터 파일은 포함되지 않아요. 서버 관리 앱은 런타임 파일과 함께 `mgr\` 폴더에 들어가고, 맨 위의 `Hz46.Mgr.cmd`가 그 앱을 열어요. `SHA256SUMS`에는 `mgr/` 아래 파일도 모두 실려요. 봉인 해제 도구 `hz-unseal`은 서버 zip에 들어가지 않아요(열쇠 PC 키트로만 나가요). 예전 판에서 올린 서비스 폴더에 남은 `hz-unseal.exe`는 지워요.
- 앞단 HTTPS 프록시로는 같은 서버의 Caddy 2.8.0 이상(ECH 헤더까지 쓰려면 2.10.0 이상, [`deploy/windows/Caddyfile.example`](deploy/windows/Caddyfile.example), 접속 주소 평문 로그 제외)을 두고 `hz-server`는 `HZ_BIND=127.0.0.1:4646`만 여는 구성을 권장해요. 이 Caddyfile은 방문자의 출발 포트와 요청이 도착한 주소·포트, 그리고 `/diagnosis` 표시 전용 HTTP 프로토콜·TLS 버전·암호 스위트·ECH 여부·키 교환 방식(예: 양자 내성 하이브리드 `X25519MLKEM768`)을 헤더로 덮어써 넘기고, `hz-server.env.example`의 `HZ_CLIENT_PORT_HEADER`, `HZ_SERVER_IP_HEADER`, `HZ_SERVER_PORT_HEADER`, `HZ_HTTP_PROTO_HEADER`, `HZ_TLS_VERSION_HEADER`, `HZ_TLS_CIPHER_HEADER`, `HZ_TLS_ECH_HEADER`, `HZ_TLS_GROUP_HEADER`가 그 헤더를 읽어요.
- **46Hz용 Caddy 빌드**: Caddy의 기본 자리표시자에는 키 교환 방식이 없어서, [`deploy/caddy/hztls`](deploy/caddy/hztls)의 작은 모듈(`hz_tls_info`, 자리표시자 `{hz.tls.group}`)을 넣은 caddy.exe를 써요. [`deploy/caddy/Build-Caddy.ps1`](deploy/caddy/Build-Caddy.ps1)이 xcaddy로 Caddy v2.11.9에 Cloudflare DNS 모듈(ECH)과 이 모듈을 넣어 빌드하고 SHA256을 적어요. 자세한 내용은 [`deploy/caddy/README.md`](deploy/caddy/README.md)에 있어요.
- **HTTP/3 (선택)**: Windows에서는 `::`에 묶인 QUIC 소켓이 도착 주소를 몰라서, Caddy를 서버 주소에 묶을 때(`default_bind`)만 HTTP/3를 켜요. 주소가 DHCP로 바뀔 수 있으면 패키지의 `Watch-CaddyBind.ps1 -Install`이 5분마다 주소를 확인해 `caddy validate`를 통과한 사본으로만 `default_bind`를 고치고 Caddy를 다시 시작해요. 등록할 때 SYSTEM으로 검사를 한 번 돌려 결과를 보여 줘요(`CHECKLIST.md` 4절).
- 업데이트 시에는 `Stop-Service hz-server`로 멈춘 뒤 바이너리를 교체해요. 백업은 아래 "백업과 운영 점검"의 `hz-server backup`으로 하고, 데이터베이스 파일을 직접 복사하지 않아요.
- `hz-indexer` 서비스 등록(`.\hz-indexer.exe --config C:\46Hz\indexer\indexer.toml service install`)과 운영 방법은 [`crates/hz-indexer/README.md`](crates/hz-indexer/README.md)에 있어요.

### 백업과 운영 점검

내장 SQLite는 WAL 모드라서 `46hz.db` 파일(과 `-wal`)을 복사하는 것은 백업이 아니에요. `hz-server backup`이 서버가 도는 중에도 일관된 사본을 떠요.

```powershell
# 관리자 권한 PowerShell, 서비스 폴더에서. 데이터베이스와 다른 디스크에 써요
.\hz-server.exe backup --out D:\46hz-backups --env-file C:\46Hz\hz-server.env
# 같은 백업을 뜨고 사본을 다시 읽어 확인한 뒤, 보관 기간(서버의 backupRetentionDays)이 지난 사본을 지워요 (-KeepDays로 기간, -WhatIf로 미리 보기)
.\Backup-Hz46.ps1 -OutDir D:\46hz-backups
# 오프라인 ASN 표를 매달 받는 예약 작업을 SYSTEM으로 등록해요 (-WhatIf로 미리 보기, -RunNow로 바로 한 번, -Unregister로 제거)
.\Register-AsnUpdateTask.ps1 -RunNow
```

- **사본**: `<폴더>\46hz-backup-<UTC 시각>.db`와 `sha256sum` 형식의 `<사본>.sha256`이에요. `VACUUM INTO`로 한 읽기 트랜잭션에서 뜬 사본을 한 파일짜리(롤백 저널 모드)로 바꾸고, SQLite 무결성 검사를 통과해야 남겨요. 실행한 계정, Administrators, SYSTEM만 읽을 수 있게 만들어지고, 없던 폴더도 그렇게 만들어요. 이미 있는 파일은 덮어쓰지 않고, 실패하면 사본을 남기지 않아요. 이미 있던 폴더를 다른 사용자도 읽을 수 있거나 사본이 데이터베이스와 같은 드라이브에 있으면 경고해요.
- **출력과 종료 코드**: 경로, 크기, SHA-256, 스키마 버전, 시각을 출력하고 `--json`이면 객체 하나(`engine`, `path`, `fileName`, `bytes`, `sha256`, `checksumPath`, `schemaVersion`, `createdAt`, `integrity`, `warnings`)로 내요. 종료 코드는 0 성공, 1 사본 실패(데이터베이스가 없을 때 포함), 2 사용법·설정 오류(환경 파일을 못 읽음, `--out`이 파일, PostgreSQL)예요. 상대 경로 `--out`은 명령을 실행한 폴더 기준이에요.
- **`Backup-Hz46.ps1`**: 위 명령을 `--json`으로 부르고, 사본의 크기와 SHA-256을 보고서·`.sha256`과 맞춰 본 뒤에만 그 폴더의 `46hz-backup-<시각>.db`와 `.db.sha256` 중 이름의 시각이 `-KeepDays`(기본: 실행 중인 서버의 `backupRetentionDays`, 읽지 못하면 경고와 함께 30일)보다 오래된 것을 지워요. 다른 파일과 하위 폴더는 건드리지 않고, 백업이 실패하면 아무것도 지우지 않아요. 종료 코드는 0 성공, 1 백업 실패, 2 설정 문제, 3 옛 사본 일부를 못 지움이에요. Windows PowerShell 5.1과 PowerShell 7에서 돌아요.
- **보관**: 사본에는 편지 원문, 봉인값, 다이제스트가 모두 들어 있어요. 데이터베이스만큼 비공개로 두고, 정해진 삭제가 백업에서도 끝나도록 `backupRetentionDays`(처리방침이 알리는 기간, 기본 30일)가 지나면 지워요(서버 밖에 둔 사본도 같아요). 열쇠와 환경 파일은 사본에 들어가지 않아요.
- **PostgreSQL**: `hz-server backup`은 거절하고(종료 코드 2, 연결 주소는 출력하지 않아요) `pg_dump`를 안내해요. Compose에서는 위 "Docker와 Compose"의 명령을 써요. 내장 데이터베이스를 PostgreSQL로 옮기는 방법은 바로 아래 "PostgreSQL로 옮기기"에 있어요.
- **운영 점검표**: [`deploy/windows/CHECKLIST.md`](deploy/windows/CHECKLIST.md)에 서버 PC 점검(BIOS·마이크로코드, 인텔 기본 전력 설정, 랜카드 Server 드라이버, OEM 라이선스, ECC 없음 대비, TPM), 서비스 폴더 잠금, 방화벽 80·443(UDP 443은 HTTP/3를 켤 때만), Cloudflare DNS only, Caddy 2.8.0 이상(ECH 헤더는 2.10.0 이상)·접속 로그 끄기·`/diagnosis` 연결 확인, 시각 동기화, DDNS, 봉인 열쇠, 첫 관리자, `HZ_SESSION_SECRET` 교체의 결과, 매일 백업 예약 작업과 복원 연습, 유출 대응(72시간, 30일 게시), 정기 점검 표가 있어요. Windows 릴리스 zip에도 들어 있어요.

### PostgreSQL로 옮기기 (`hz-server transfer`)

내장 SQLite로 운영하던 서버를 PostgreSQL로 바꿀 때 **한 번** 쓰는 명령이에요(서버 관리 앱에는 이전 화면이 없어요). `HZ_DB_ENGINE`만 `postgres`로 바꾸면 서버가 빈 데이터베이스로 시작하니, 그 전에 이 명령으로 모든 줄을 옮겨요. 방향은 내장 → PostgreSQL 하나뿐이고 대상은 **비어 있는** 데이터베이스여야 해요(줄이 있는 데이터베이스에 합치지 않아요).

```powershell
# 관리자 권한 PowerShell, 서비스 폴더에서. 연결 주소는 명령줄로 받지 않고 환경 파일(`--env-file`이 있으면 그 파일만, 없으면 프로세스 환경)의 DATABASE_URL에서만 읽어요
.\hz-server.exe transfer --dry-run --env-file C:\46Hz\hz-server.env   # 검사만 해요: 아무것도 쓰지 않고(스키마도 만들지 않아요) 서버가 도는 중에도 돼요
.\hz-server.exe service stop
.\hz-server.exe transfer --env-file C:\46Hz\hz-server.env             # 복사하고, 원본과 같은지 확인한 뒤에만 커밋해요
```

- **하는 일**: 원본 SQLite 파일을 읽기 트랜잭션 하나(같은 스냅숏)로 읽어 24개 테이블의 모든 줄을 PostgreSQL의 트랜잭션 하나에 넣어요. 커밋하기 전에 테이블마다 줄 수와 내용 다이제스트, `INSERT ... RETURNING`으로 확인한 이벤트 테이블의 순서, 제공 대장 사슬의 끝(줄 번호와 해시)이 원본과 같은지, 그동안 원본이 바뀌지 않았는지 확인하고, 하나라도 어긋나면 전부 되돌려요. 그때 대상에는 줄이 하나도 남지 않고(만든 스키마는 남을 수 있어요) 고친 뒤 다시 실행하면 돼요. 원본은 읽기만 해요: `hz-server backup` 사본을 `--from`으로 줘도 `.sha256`이 그대로 맞아요. 서버가 비정상 종료해 `-wal` 파일이 남은 데이터베이스만, 다음 서버 시작 때처럼 SQLite가 그 파일을 본 파일에 합쳐요(줄은 바뀌지 않아요).
- **순서**:
  1. 서버를 이 판으로 올려 한 번 시작해 둬요. 원본의 스키마 버전이 이 `hz-server`가 쓰는 버전이어야 하고, 업그레이드와 이전을 한 번에 하지 않아요.
  2. PostgreSQL에 인코딩이 `UTF8`인 **빈** 데이터베이스와 그 데이터베이스를 소유한 역할을 준비해요. 테이블은 이 명령이 만들어요. 옮기기 전에 서버를 그 데이터베이스로 시작하지 마세요: 서버는 시작하면서 지원 기관 목록 같은 줄을 넣어서, 그 뒤에는 비어 있지 않다고 거절해요(데이터베이스를 다시 만들어야 해요). 다른 PC의 PostgreSQL이면 주소에 `sslmode=verify-full`을 써요(이 연결로 모든 편지가 지나가요). 다른 회사나 다른 나라의 PostgreSQL을 쓰면 처리자와 처리 국가가 바뀌므로 옮기기 **전에** 개인정보 처리방침을 먼저 고쳐야 하고, 권장 구성은 이 서버 PC에 두는 거예요. PostgreSQL 자체 서버 로그에 편지 원문이나 키 값이 남지 않도록 하는 설정(`log_error_verbosity = terse`, `log_statement = 'none'`)과 데이터·로그 폴더 권한 점검은 [`deploy/windows/CHECKLIST.md`](deploy/windows/CHECKLIST.md) 9절을 따르세요.
  3. `HZ_DB_ENGINE`은 `embedded`인 채로 `DATABASE_URL`만 `config set --stdin`(또는 서버 관리 앱 Settings의 쓰기 전용 칸)으로 넣어요. 내장 엔진은 이 값을 쓰지 않아서 도는 서버는 달라지지 않아요.
  4. `transfer --dry-run`으로 미리 봐요. 원본(스키마 버전, 무결성, 외래 키, 제공 대장)과 대상(인코딩, 스키마, 비어 있는지)을 검사하고, 원본을 한 번 다 읽어 테이블별 줄 수와 PostgreSQL이 받지 않을 값(U+0000이 든 글 등)이 있는지 알려 줘요.
  5. 서비스를 멈추고 `transfer`를 실행해요. 서버가 응답하는 동안에는 거절해요(복사한 뒤에 쓰인 줄을 잃으니까요). 첫 줄 `transferred <줄 수> rows in 24 tables to PostgreSQL: verified and committed`, `target:`의 `DATABASE_URL` 출처(`environment file` 또는 `process environment`), `register:` 줄(`head: entry <번호> <해시>`, 비어 있으면 `register: empty (0 entries)`)을 확인해요.
  6. `config set --stdin`으로 `HZ_DB_ENGINE=postgres`만 바꿔요(이때 `config set`이 데이터는 옮겨지지 않는다는 경고를 내요). **다른 값은 그대로 둬요.** `HZ_MIGRATION_CODE_PEPPER`, `HZ_SESSION_SECRET`, `HZ_SETTINGS_ENCRYPTION_KEY`, `HZ_WEBAUTHN_RP_ID`, 봉인 열쇠가 달라지면 줄을 모두 옮겼어도 이동 코드, 운영진 로그인, 저장된 설정을 쓸 수 없어요.
  7. 서비스를 시작하고 확인해요: `/api/v1/health`의 `dbEngine`이 `postgres`이고 `schemaVersion`이 그대로인지, `hz-server verify-register`가 5단계의 보고서와 같은 사슬의 끝을 출력하는지(대장이 비어 있으면 보고서는 `register: empty (0 entries)`이고 `verify-register`는 비어 있다고 알려요), `origin stats`의 건수가 같은지, 운영진이 패스키로 로그인되는지.
- **옮긴 뒤**: `hz-server backup`(과 `Backup-Hz46.ps1`)은 PostgreSQL에서 거절하니, 예약해 둔 백업을 `pg_dump`로 바꾸고 복원 연습을 다시 해요. 옛 SQLite 파일은 새 데이터베이스를 믿게 될 때까지만 되돌아갈 길이에요(`HZ_DB_ENGINE`을 `embedded`로 되돌려 시작해요). 되돌리면 바꾼 뒤 PostgreSQL에 쓰인 줄을 잃을 뿐 아니라, 그사이 PostgreSQL에서 지운 편지·편지함, 스케줄러가 지운 만료 기록, 비활성화한 운영진 계정, 삭제한 패스키, 폐기된 운영진 토큰도 다시 살아나요: 운영진 비활성화와 패스키 삭제는 손으로 바로 다시 적용하고(만료된 기록은 스케줄러가 다시 지워요), 되돌린 사실을 운영 기록에 남기며 되돌리기 창은 짧게 두세요. `46hz.db`와 `-wal`, `-shm`, 옛 `46hz-backup-*.db` 사본에는 편지와 봉인값이 그대로 들어 있으니 `backupRetentionDays` 안에 지워요.
- **출력과 종료 코드**: 요약 한 줄, 원본(파일과 `-wal`을 합한 `sizeBytes` / `bytes`)과 대상(`urlSource`: `"environment file"` 또는 `"process environment"`), 제공 대장의 끝, 테이블별 줄 수, 검사 목록(`ok` / `FAIL`), 다음에 할 일을 영어로 출력하고, `--json`이면 객체 하나(`dryRun`, `committed`, `source`, `target`, `tables`, `totalRows`, `register`, `checks`, `nextSteps`)로 내요. 연결 주소(호스트, 사용자, 데이터베이스 이름 포함)와 줄의 내용은 어떤 출력에도 나오지 않고, 명령줄에 잘못 넘긴 위치 인자나 URL 모양 인자도 오류 메시지에 되풀이하지 않아요. `--env-file`을 주면 `DATABASE_URL`을 **그 파일에서만** 읽고(프로세스 환경으로 폴백하지 않아요), 없을 때만 프로세스 환경을 봐요. 종료 코드는 0 옮기고 확인함(`--dry-run`은 모든 검사 통과), 1 검사가 거절했거나 커밋 전 실패(아무것도 커밋하지 않았고, 거절이면 보고서는 그대로 출력해요; 단, `COMMIT` 자체가 오류로 끝난 경우만 커밋 여부를 알 수 없다는 메시지와 함께 1로 끝나니 PostgreSQL을 먼저 확인하고 줄이 있으면 데이터베이스를 지우고 다시 만든 뒤 실행해요), 2 사용법·설정 오류(`DATABASE_URL` 없음, 환경 파일을 못 읽음, 원본 파일 없음, `HZ_DB_ENGINE`이 이미 `postgres`인데 `--from` 없음)예요. `--from <파일>`은 설정된 내장 데이터베이스 대신 읽을 SQLite 파일이고, 상대 경로는 명령을 실행한 폴더 기준이에요.
- **더 보기**: Windows Server에서의 준비와 점검(PostgreSQL을 루프백에만, 로그 설정과 폴더 권한, 비밀번호가 든 주소 넣기, 백업 작업 바꾸기, 재부팅 뒤 확인)은 [`deploy/windows/CHECKLIST.md`](deploy/windows/CHECKLIST.md) 9절의 "PostgreSQL로 옮기기"에, Compose로 옮기는 명령은 위 "Docker와 Compose"에 있어요.

### 서버 관리 앱 (`Hz46.Mgr.exe`)

서버 PC에서 아이콘 하나로 `hz-server`와 `hz-indexer`를 관리하고 지켜보는 WinUI 3 앱이에요([`apps/native/mgr`](apps/native/mgr)). 운영자 도구라서 화면은 영어만 쓰고, 문구는 앱 자체의 [`Strings/en-US/Resources.resw`](apps/native/mgr/Strings/en-US/Resources.resw)에 있어요(이용자·운영진 화면의 `shared/locales` 규칙의 예외). 설정 항목 설명과 검사 메시지는 `hz-server`가 영어로 내려 주는 것을 그대로 보여 줘요.

| 화면 | 하는 일 |
| :--- | :--- |
| Overview | 서비스 상태와 시작·중지·다시 시작(확인 대화상자), 이 PC 주소로의 응답 확인, 버전, 켜진 시간. 운영 검사 실패, 봉인 실패·주소 없음 건수, 곧 만료되는 열쇠, 시계 동기화 안 됨(`w32tm /query /status`), 디스크 부족, 로그인할 수 있는 관리자 없음(ACTIVE ADMIN 중 패스키가 있거나 아직 유효한 등록 단어가 있는 계정이 하나도 없음)을 맨 위 경고로 보여 줘요. 시험용 "Run in this window"(창을 닫으면 같이 끝나는 자식 프로세스) |
| Settings | `config describe`로 만든 환경 파일 편집. 비밀 값은 "set/not set"과 쓰기 전용 칸뿐이고, 저장 전 `config check`, 저장 뒤 "다시 시작해야 적용" 안내, `HZ_SESSION_SECRET` 교체와 `HZ_DB_ENGINE` 전환 경고 |
| Staff | 운영진 목록(패스키 수와 등록 대기), 만들기, 새 등록 단어 발급(`staff reset`: 모든 패스키 삭제, 대화상자에 한 번만 표시), 끄기·켜기 |
| Seal and records | 서명 열쇠·대표 공개 열쇠의 지문과 만료일, 봉인 상태별 건수(24시간, 30일, 전체), 보관 개월 수. **봉인을 여는 기능은 없어요** |
| Configuration history | 설정 기록 목록, 차이 보기, 비밀이 아닌 값 되돌리기(확인 대화상자), 스냅숏 |
| Logs | 오늘 로그의 끝부분, 수준 필터, 폴더 열기 |
| Indexer | `hz-indexer` 서비스 상태와 시작·중지·다시 시작, 이 PC 주소로의 응답과 서명된 서버 목록(서버 수와 상태, 목록을 만든 시각, 서명 열쇠 ID, 앱이 고정하는 공개 열쇠), `indexer.toml`과 servers 파일 편집. 초안은 `config write --dry-run`으로 검사하고, 저장은 `hz-indexer`의 검사를 통과할 때만 파일을 바꾸며 설정 기록에 남겨요. 실행 중인 인덱서가 설정과 다른 열쇠로 서명하면 다시 시작하라고 알려 줘요. 서명 열쇠 파일은 읽지 않아요 |
| First-run setup | 환경 파일과 비밀 값 만들기 → 봉인 열쇠(서명 열쇠 생성, 대표 공개 열쇠 가져오기와 검사) → 주소·포트 → 서비스 등록과 시작 → 첫 관리자(등록 단어 한 번 표시, 패스키는 이 PC 주소가 아니라 공개 도메인 `https://<HZ_WEBAUTHN_RP_ID>/admin`에서 등록) → 웹 관리 콘솔 열기 |

- **지키는 것**: 데이터베이스를 직접 열지 않고 설정 규칙도 다시 만들지 않아요. 같은 설치의 `hz-server.exe` · `hz-indexer.exe`(앱 옆, 없으면 한 폴더 위)를 `--json` 명령으로 부르고 결과만 보여 줘요. 비밀 값은 다시 보여 주지 않고 명령줄 인자 대신 표준 입력으로 넘기며, 밖으로 나가는 통신(원격 측정, 업데이트 확인)은 없어요. 웹 콘솔(`/admin/settings`)이 맡는 운영 수치는 다루지 않고 그 콘솔을 여는 버튼만 둬요.
- **권한과 실행**: 매니페스트가 관리자 권한을 요구해요(환경 파일은 Administrators · SYSTEM · 서비스만 읽고, 서비스 제어에도 권한이 필요해요). 서버는 Windows 서비스로 돌고 앱은 조종판이라서, 앱을 닫거나 로그아웃해도 서버는 계속 돌아요. Windows Server는 **데스크톱 환경**이어야 하고(Server Core에서는 뜨지 않아요), 운영 서버(Windows Server 2025)에서 뜨는지는 처음 한 번 확인해야 해요.
- **명령줄**: `--tools-dir <폴더>`(프로그램 위치), `--env-file <경로>`(이번 실행의 환경 파일), `--indexer-config <경로>`(이번 실행의 `indexer.toml`), `--preferences <파일>`(기본은 `%LOCALAPPDATA%\46Hz\Hz46.Mgr\preferences.json`; 비밀 값은 들어가지 않아요).
- **배포**: `npm run package:windows`가 앱을 자체 포함(.NET과 Windows App SDK 런타임 포함)으로 게시해 zip의 `mgr\` 폴더에 넣고, 맨 위의 `Hz46.Mgr.cmd`가 관리자 권한을 요청하며 앱을 열어요. 단일 파일 게시(`PublishSingleFile`)가 Windows Server에서 안정적으로 뜨는지는 아직 시험하지 않았어요(미결). 확인되기 전까지는 폴더 배치를 써요.
- **검증**: `npm run verify:mgr`가 임시 폴더에 `hz-server`와 `hz-indexer`를 띄우고, 앱을 관리자 권한 없이(`__COMPAT_LAYER=RunAsInvoker`, 버린 환경 설정 파일로) 열어 모든 화면을 UI Automation으로 돌며 화면이 프로그램에서 문서를 받았는지와 조작 대상 44×44 이상·이름을 검사해요. 버튼은 누르지 않아요.

### 서버 관리 명령 (서버 관리 앱 `Hz46.Mgr.exe`와 공용)

서버 관리 앱이 부르는 명령을 운영자도 그대로 쓸 수 있어요. 모든 명령은 사람이 읽는 영어 문장을 내고, `--json`을 붙이면 표준 출력에 JSON 문서 하나만 내요(오류는 표준 오류로만 나가서 `--json` 출력은 문서 하나이거나 비어 있어요). 종료 코드는 0 성공, 1 실패, 2 사용법 오류예요. `config check`와 `hz-indexer config check|write|restore`는 설정이 검사를 통과하지 못하면 보고서를 낸 뒤 1로 끝나고, `transfer`도 검사 하나라도 거절하면 보고서를 낸 뒤 1로 끝나며(커밋 자체의 오류를 빼면 아무것도 커밋하지 않아요; 서버 관리 앱에는 이 명령의 화면이 없어요), `manage status`, `seal status`, `service status`는 서비스가 꺼져 있거나 없어도 그것이 답이라서 0으로 끝나요.

```powershell
# 관리자 권한 PowerShell, 서비스 폴더에서
.\hz-server.exe manage status --json                    # 서비스 상태·PID·계정·명령줄, 환경 파일, /api/v1/health 응답(이 PC 주소만), 버전, 오늘 로그 파일, 설정 기록 위치
.\hz-server.exe service restart --json                  # start | stop | restart | status (start·restart는 시작 전에 설정 스냅숏을 기록)
.\hz-server.exe seal status --env-file C:\46Hz\hz-server.env --json   # 서명 열쇠·대표 공개 열쇠 지문과 만료일, 열쇠 파일 권한 (여는 기능 없음)
.\hz-server.exe origin stats --env-file C:\46Hz\hz-server.env --json  # 봉인 상태별 건수
.\hz-server.exe config describe --json                  # 환경 변수 전체 목록: 이름, 묶음, 종류, 비밀 여부, 운영 필수, 기본값, 영어 설명
.\hz-server.exe config show --env-file C:\46Hz\hz-server.env --json   # 현재 값 (비밀은 "set"/미설정만)
.\hz-server.exe config check --env-file C:\46Hz\hz-server.env --json  # 서버를 켜지 않고 운영 검사 그대로
'{"HZ_BIND": "127.0.0.1:4700", "HZ_MCP_TOKEN": null}' | .\hz-server.exe config check --env-file C:\46Hz\hz-server.env --stdin --json   # 저장하면 어떻게 되는지 미리
'{"HZ_BIND": "127.0.0.1:4700"}' | .\hz-server.exe config set --env-file C:\46Hz\hz-server.env --stdin --json
.\hz-server.exe config generate-secret HZ_SESSION_SECRET --env-file C:\46Hz\hz-server.env   # 값은 어디에도 출력하지 않아요 (이미 있으면 --replace 필요)
.\hz-server.exe config history --env-file C:\46Hz\hz-server.env       # diff <기록> | restore <기록> | snapshot
.\hz-server.exe staff list --env-file C:\46Hz\hz-server.env --json    # 계정마다 passkeys, enrollmentPending, enrollmentExpiresAt; add | reset의 등록 단어는 그 JSON의 words에 한 번만
.\hz-server.exe transfer --dry-run --env-file C:\46Hz\hz-server.env --json   # 내장 → PostgreSQL 이전을 검사만(아무것도 쓰지 않아요); --dry-run을 빼면 서비스를 멈춘 뒤 한 번 옮겨요 (위 "PostgreSQL로 옮기기", 서버 관리 앱에는 이전 화면이 없어요)
.\hz-indexer.exe --config C:\46Hz\indexer\indexer.toml manage status --json
Get-Content servers.new.toml -Raw | .\hz-indexer.exe --config C:\46Hz\indexer\indexer.toml config write servers --stdin --json
```

- **비밀 값**: 세션 비밀, 페퍼, 설정 암호화 열쇠, MCP 토큰, AI 키, `DATABASE_URL`은 명령줄 인자로 받지 않아요. `config set`은 표준 입력의 JSON 객체(`{"이름": "값", "지울 이름": null}`)로 받고, `config generate-secret`은 서버가 직접 만들어 넣어요. `config show`는 설정 여부만, 기록은 지문만 남기고, 어떤 출력과 로그에도 값이 나오지 않아요. `config describe`에 없는 변수도 비밀로 취급해 값을 보여 주지 않아요.
- **환경 파일 고쳐 쓰기**: 주석·순서·줄바꿈 형식을 그대로 두고 바뀐 줄만 고쳐요(Windows PowerShell 5.1이 표준 입력 앞에 붙이는 UTF-8 BOM도 받아들여요). 임시 파일에 비공개로 쓴 뒤 `ReplaceFileW`로 바꿔 넣어서 서비스 설치가 준 권한(Administrators, SYSTEM, 서비스 계정 읽기)이 유지돼요. 파일이 없으면 Administrators와 SYSTEM만 열 수 있는 새 파일로 만들어요(처음 설정 마법사). `HZ_SESSION_SECRET`을 바꾸면 모든 운영진 세션과 쓰지 않은 등록 단어가 무효가 되고(패스키는 그대로), 페퍼를 바꾸면 모든 이동 코드가 무효가 되며, `HZ_WEBAUTHN_*`를 바꾸면 등록한 패스키를 못 쓸 수 있고, `HZ_DB_ENGINE`을 `postgres`로 바꾸거나 `postgres` 상태에서 `DATABASE_URL`을 바꾸면 데이터가 자동으로 옮겨지지 않는다는 경고를 함께 내요. 바꾼 값은 서비스를 다시 시작해야 적용돼요(`restartRequired`).
- **설정 기록**: `config set`, `generate-secret`, `restore`, `snapshot`, `service start|restart`가 서비스 폴더의 `data\config-history`(`HZ_CONFIG_HISTORY_DIR`로 변경)에 기록해요. 원격 저장소가 없는 표준 Git 저장소(bare)이고 git 프로그램 없이 서버가 직접 쓰며, Administrators와 SYSTEM만 열 수 있어요. 환경 파일은 주석을 빼고 비밀 값을 `set:<SHA-256 앞 8자리>`로 바꾼 사본, `settings.toml`은 그대로, 설정 덮어쓰기 파일은 AI 키를 지문으로 바꿔서, `HZ_CADDYFILE_PATH`가 가리키는 Caddyfile은 그대로, `snapshot`은 웹 콘솔에서 바꾼 운영 수치(유효 설정, AI 키 제외)까지 담아요. 기록 하나에는 시각, Windows 사용자 이름, 바뀐 변수와 파일 이름만 적고 값은 메시지에 쓰지 않아요. `restore`는 비밀이 아닌 값과 `settings.toml`만 되돌리고 비밀은 현재 값을 유지해요. 기록에 실패해도 저장은 그대로 두고 경고만 내요. 일반 Git 도구로도 볼 수 있어요(`git -C data\config-history log -p`; 다른 관리자 계정이면 `git config --global --add safe.directory <경로>`가 필요할 수 있어요). 이 모듈은 압축되지 않은 객체만 읽으므로 `git gc`는 돌리지 마세요(저장소 설정에서 자동 압축을 꺼 두었어요).
- **인덱서**: `hz-indexer`도 `manage status`, `service start|stop|restart|status`, `config check|write indexer|servers|history|diff|restore|snapshot`을 같은 규칙으로 가져요. `config write`는 검사를 통과할 때만 파일을 바꾸고(`--dry-run`은 검사만), 기록은 설정 파일 옆 `config-history`에 남겨요. 서명 열쇠 파일은 기록하지 않아요.
- 서버 관리 앱의 경고(시계 동기화는 `w32tm /query /status`, 로그는 `todayLog` 파일)는 앱이 직접 확인해요.

## 개발

**도구 점검 및 계약 코드 생성**

```powershell
npm run doctor                 # 필수·선택 도구 버전 점검 (변경 없음, 에이전트용 JSON은 -- --json)
npm run contracts              # hz-server OpenAPI 내보내기 + 전체 생성 파일 갱신
npm run codegen                # shared/ 검증 및 웹·MAUI·WinUI 생성 파일 재작성
npm run codegen:check          # 쓰기 없이 계약 최신 여부 검사
npm run tokens:m3              # 브랜드 기준색으로 Android Material 3 색 역할 재계산
```

사용자에게 보이는 문구는 `shared/locales/{ko_KR,en_US,zh_CN}.json` 세 파일에만 적고 `npm run codegen`을 실행하세요(`GENERATED` 머리말이 있는 파일은 직접 수정하지 않아요). 세부 규칙은 [`shared/README.md`](shared/README.md)를 참고하세요.

**검증 게이트**

```powershell
npm run gate:changed           # 변경된 경로에 해당하는 게이트만 실행 (-- --list 미리 보기, -- --since <ref> 지정 가능)
npm run gate:all               # 전체 26개 게이트 순서대로 실행
npm test                       # 단위 수준 전체 테스트 (codegen:check, contracts, launcher, scripts, rust, web, native)
```

영역별로 직접 실행할 수 있는 주요 게이트예요.

- **Rust**: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo clippy -p hz-server --all-targets --features embed-web --locked -- -D warnings`, `cargo test --workspace --locked` (PostgreSQL 테스트를 함께 돌릴 때는 일회용 DB로 `HZ_TEST_DATABASE_URL` 지정, `hz-server transfer`의 실제 복사 시험은 이 값이 있을 때만 돌아요; `hz-unseal` 시험도 들어 있어요). `hz-seal`이나 `hz-unseal`을 바꾸면 OpenSSL 3.5+ 비상 경로 시험도 WSL2/로컬에서 돌려요: `HZ_TEST_OPENSSL=/usr/bin/openssl cargo test -p hz-unseal --test openssl_fallback` (OpenSSL 3.5 이상)
- **웹**: `npm run lint`, `npm run test:web`, `npm run build:web`, `npm run build:web:export`
- **네이티브**: `npm run test:native` (`test:maui` 별칭), `dotnet test apps/native/tests -c Release`, `dotnet build apps/native/Hz46.Maui.sln -c Release`, `dotnet build apps/native/Hz46.WinUI.sln -c Release -p:Platform=ARM64` (`-p:Platform=x64` 포함), 서버 관리 앱은 `dotnet build apps/native/Hz46.Mgr.sln -c Release -p:Platform=ARM64` (`-p:Platform=x64` 포함), 열쇠 PC 앱은 `dotnet build apps/native/Hz46.Unseal.sln -c Release -p:Platform=ARM64` (`-p:Platform=x64` 포함)
- **종단 간 검증**: `npm run verify:backend`, `npm run verify:web` (`-- --embedded` 포함), `npm run verify:maui`, `npm run verify:winui`, `npm run verify:mgr` (서버 관리 앱, 로그인한 데스크톱 세션에서)

**플랫폼 환경 · CI 러너 · 절차 스킬**

- **Windows on Arm**: 매 PowerShell 세션마다 `. scripts/windows-arm64/Enter-DevShell.ps1`로 개발 셸을 열어요. 네이티브 ARM64 툴체인, PostgreSQL 테스트 스크립트, 자체 호스팅 러너 설정은 [`scripts/windows-arm64/README.md`](scripts/windows-arm64/README.md)에 있어요.
- **WSL2 (Linux 빌드 · Docker · 변이 테스트)**: 툴체인 설치, 정적 musl 바이너리, `cargo-mutants` 변이 테스트, Linux CI 러너(`scripts/wsl/start-ci-runner.cmd`) 설정은 [`scripts/wsl/README.md`](scripts/wsl/README.md)에 있어요.
- **CI 워크플로와 러너**: [`.github/workflows/ci.yml`](.github/workflows/ci.yml), [`maui-windows-arm64.yml`](.github/workflows/maui-windows-arm64.yml), [`winui-windows-arm64.yml`](.github/workflows/winui-windows-arm64.yml), [`release.yml`](.github/workflows/release.yml)로 구성되어 있어요. 이 공개 저장소에서는 모두 GitHub 호스티드 러너에서 실행돼요. 비공개 사본에서 자체 호스팅 러너를 쓰는 방법(`HZ_SELF_HOSTED_RUNNER` · `HZ_LINUX_RUNNER` 저장소 변수)은 [`scripts/windows-arm64/README.md`](scripts/windows-arm64/README.md)와 [`scripts/wsl/README.md`](scripts/wsl/README.md)에 있어요. 공개 저장소에는 자체 호스팅 러너를 등록하지 않아요.
- **절차 스킬 (`.agents/skills/`)**: 작업별 세부 절차는 [`46hz-windows-shell`](.agents/skills/46hz-windows-shell/SKILL.md), [`46hz-add-migration`](.agents/skills/46hz-add-migration/SKILL.md), [`46hz-add-api-route`](.agents/skills/46hz-add-api-route/SKILL.md), [`46hz-add-locale-key`](.agents/skills/46hz-add-locale-key/SKILL.md), [`46hz-release`](.agents/skills/46hz-release/SKILL.md)를 참고하세요.

## 기여와 제보

- **기여**: 누구나 기여할 수 있어요. 방법과 지킬 점은 [`CONTRIBUTING.md`](CONTRIBUTING.md)에 있어요.
- **이슈**: 버그, 빌드와 설치 문제, 기술 제안과 질문처럼 기술에 관한 이슈를 받아요. 이슈는 누구나 볼 수 있으니 고민이나 개인적인 이야기는 적지 말아 주세요. 지금 힘든 일이 있다면 가까운 응급 서비스나 지원 기관에 연락해 주세요(<https://zetin.46hz.kr/support-resources>).
- **보안 취약점**: 공개 이슈로 올리지 말고 [`SECURITY.md`](SECURITY.md)에 적힌 방법으로 비공개로 알려 주세요.
- **이름과 로고**: 쓰는 규칙은 [`TRADEMARK.md`](TRADEMARK.md)에 있어요. 이 코드의 기본 이름은 "46Hz"예요. 서비스를 운영할 때는 [`settings.toml`](settings.toml)의 `[brand]`나 `/admin/settings`에서 여러분의 이름을 정하세요(`reading`에 한글 읽기를 적으면 한국어 첫 화면에서 이름 옆에 보여요). 화면 문구는 그 이름을 `{brand}` 자리에 넣어 보여 줘요. 미리 만들어 두는 화면(제목, 설명, 머리말)에도 그 이름을 넣으려면 웹을 빌드할 때 `NEXT_PUBLIC_HZ_BRAND_NAME` · `_TITLE` · `_TAGLINE` · `_READING`을 주세요([`.env.example`](.env.example)).
- **소스 코드 링크**: 서비스의 바닥글은 실행 중인 판의 소스를 가리켜요(`Cargo.toml`의 `repository`, GitHub라면 빌드한 커밋까지). 고친 판으로 서비스를 운영한다면 `repository`를 여러분의 저장소로 바꿔 주세요. 이용자가 그 판의 소스를 받을 수 있어야 해요(AGPL 13조).

## 라이선스

Copyright (C) 2026 46Hz authors

46Hz 핵심 소프트웨어는 **AGPL-3.0-or-later** 라이선스([`LICENSE`](LICENSE))로 배포돼요. 이 라이선스는 이름과 로고를 상표로 쓸 권리를 주지 않아요([`TRADEMARK.md`](TRADEMARK.md)). 직접 의존성 라이브러리, 번들 글꼴(나눔스퀘어라운드, 마루 부리, Resource Han Rounded SC), 아이콘(Material Symbols Rounded), 그리고 운영진 패스키 등록 단어 생성에 사용한 EFF Large Wordlist(CC BY 3.0 US, [`crates/hz-core/src/staff_words.txt`](crates/hz-core/src/staff_words.txt))의 저작권과 라이선스 고지는 [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)에서 확인할 수 있어요.
