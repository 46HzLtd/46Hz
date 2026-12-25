# 구조

크레이트와 앱이 각각 무엇을 맡는지 적었어요.

[문서 안내로 돌아가기](../README.md#문서)

- 모든 데이터와 비즈니스 로직은 Rust가 담당해요.
- 웹과 네이티브 앱은 데이터베이스 드라이버나 SQL 없이 `hz-server`의 REST + SSE API(`/api/v1/*`)만 호출해요.
- 크레이트 간 의존성은 아래 방향으로만 흐르고, 다른 크레이트가 `hz-server`를 가져오지 않아요.

## Rust 크레이트

| 경로 | 역할 |
| :--- | :--- |
| `crates/hz-core` | 도메인 모델, 계층형 실시간 설정(`settings.toml`), 이메일·비밀번호 없는 자격 증명(편지함 열쇠 다이제스트), 공명·리스 규칙 |
| `crates/hz-storage` | `StorageEngine` 트레이트(내장 SQLite WAL · PostgreSQL), 양쪽 엔진 SQL 마이그레이션(`migrations/`) |
| `crates/hz-ai` | Gemini(Interactions API) · OpenAI 호환 · Amazon Bedrock(Converse API) 전송, 선택적 1단계 로컬 PII 모델(`HZ_AI_PII_*`), 오프라인 PII 스크러버와 위기 스캐너 |
| `crates/hz-scheduler` | 지연 배달, 답장 리스 만료, 대기 중인 로컬 가림 처리(`mask_state = PENDING`), 기한이 지난 출처 기록·봉인 사본·보내지 않은 편지·검토 이력·세션과 오래 쓰지 않은 편지함 정리(보존 요청이 걸린 것은 건너뜀), 기한이 지난 보존 요청 종료 |
| `crates/hz-server` | `axum` REST + SSE API, 운영진 인증, 레이트 리밋, MCP 엔드포인트(`/api/v1/mcp`), OpenAPI 생성, 선택형 내장 웹 UI(`embed-web`) |
| `crates/hz-indexer` | 네이티브 클라이언트용 Ed25519 서명 서버 디렉터리(사용자 데이터 비저장, [`crates/hz-indexer/README.md`](../crates/hz-indexer/README.md)) |
| `crates/hz-platform` | OS 연동(비공개 파일/폴더 권한, 환경 파일, 일별 로그 파일, Windows 서비스 호스트) |
| `crates/hz-seal` | 출처·원문(`46hz-raw-v1`)·삭제 사본·제공 묶음 봉인의 쓰는 쪽(서버 서명 + 대표의 순수 양자 내성 v4 공개 열쇠로 암호화), 공개 키·서버 서명·묶음 검사. 봉인을 열지는 않아요 ([`crates/hz-seal/README.md`](../crates/hz-seal/README.md)) |
| `crates/hz-unseal` | 대표의 오프라인 열쇠 PC 전용 통합 봉인 해제 도구 `hz-unseal`: 봉인 열쇠를 만들고 봉인값과 묶음을 메모리에서 열어 확인해요. 바이너리 전용이라 어떤 크레이트도 의존하지 않고, 서버 zip·컨테이너 이미지·Linux tarball에 들어가지 않으며 열쇠 PC 키트로만 나가요 ([`crates/hz-unseal/README.md`](../crates/hz-unseal/README.md)) |

## 웹 앱

| 경로 | 역할 |
| :--- | :--- |
| `apps/web` | Next.js 순수 프런트엔드(standalone 프록시 또는 `embed-web`용 정적 export `apps/web/out`) |

## 네이티브 앱

| 경로 | 역할 |
| :--- | :--- |
| `apps/native/core` | `Hz46.Core`: 공용 API/SSE 클라이언트, 디렉터리 클라이언트, SQLCipher 소장함, 오프라인 위기 지원, 로캘, 뷰 모델 |
| `apps/native/tests` | `Hz46.Tests`: `Hz46.Core` 단위 및 종단 간 테스트, 서버 관리 앱 핵심(`Hz46.Mgr.Core`) 단위 테스트(`Manager/`), 열쇠 PC 앱 핵심(`Hz46.Unseal.Core`) 단위·통합 테스트(`Unseal/`) |
| `apps/native/maui` | `Hz46.Maui` ([`Hz46.Maui.sln`](../apps/native/Hz46.Maui.sln)): .NET MAUI Android 앱(Windows 헤드 없음; iOS/Mac Catalyst는 macOS 전용) |
| `apps/native/winui` | `Hz46.WinUI` ([`Hz46.WinUI.sln`](../apps/native/Hz46.WinUI.sln)): 네이티브 WinUI 3 Windows 앱(`win-arm64` · `win-x64`) |
| `apps/native/mgr` | `Hz46.Mgr` ([`Hz46.Mgr.sln`](../apps/native/Hz46.Mgr.sln)): 서버 PC용 WinUI 3 서버 관리 앱 `Hz46.Mgr.exe`(한국어·영어 화면, 관리자 권한). 로직은 `Core/`(`Hz46.Mgr.Core`)에 있고 `hz-server` · `hz-indexer`의 `--json` 명령만 불러요([Windows 서버 운영](operations/windows.md)) |
| `apps/native/unseal` | `Hz46.Unseal` ([`Hz46.Unseal.sln`](../apps/native/Hz46.Unseal.sln)): 대표의 오프라인 열쇠 PC용 WinUI 3 앱 `Hz46.Unseal.exe`(한국어 우선, `win-arm64` · `win-x64`). 열쇠 만들기, 복원 연습, 묶음 열기를 안내하고 키트의 `hz-unseal --json`만 불러요. 네트워크 코드가 없어요([출처 봉인과 열쇠 PC](operations/origin-seal.md)) |

## 공유 계약

| 경로 | 역할 |
| :--- | :--- |
| `shared/` | 로캘(`locales/`), 디자인 토큰(`tokens/`), OpenAPI 및 호환 기준선(`openapi/`), 픽스처(`fixtures/`), 로고(`brand/`), 계약 생성기(`scripts/`) — [`shared/README.md`](../shared/README.md) |

## 그 밖의 폴더

| 경로 | 역할 |
| :--- | :--- |
| `docker/`, `compose.yaml` | 컨테이너 이미지와 Compose 구성 ([Docker와 Compose](operations/docker.md)) |
| `deploy/` | Windows 서버 배포 예시와 점검표(`windows/`), Caddy 빌드(`caddy/`), 열쇠 PC 안내문(`keypc/`) |
| `scripts/` | 검증 스크립트(`verify_*.ts`), 게이트 실행기(`gate.ts`), 패키지 스크립트(`package_*.ts`), CI와 WSL2 보조 스크립트 |
| `start.ts` | 개발 서버와 실행기 ([개발 서버 실행](development.md#개발-서버-실행)) |
