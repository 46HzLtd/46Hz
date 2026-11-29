# 설정과 환경 변수

설정이 어디에서 오는지, 운영에 꼭 필요한 환경 변수가 무엇인지, 서비스 이름과 소스 링크를 어떻게 정하는지 적었어요.

[문서 안내로 돌아가기](../../README.md#문서)

## 설정이 오는 곳

- 설정은 기본값 → [`settings.toml`](../../settings.toml) → `.settings.override.json` → 데이터베이스 `system_settings` 행(`/admin/settings`에서 편집) 순서로 덮어써요.
- 비밀 값은 환경 변수로만 넣어요.
- 서버가 아는 환경 변수 전체(이름, 기본값, 영어 설명)는 `hz-server config describe`가 보여 줘요. 자주 쓰는 변수의 설명은 [`.env.example`](../../.env.example)과 Windows 서비스용 [`hz-server.env.example`](../../hz-server.env.example)에 있어요.

## 운영 모드 필수 변수

`HZ_ENV=production`에서는 아래 값이 누락되거나 기준보다 짧으면 시작을 거부해요. 운영 모드로 시작하면 개발용 운영진 계정을 비활성화해요.

- `HZ_SESSION_SECRET`: 32바이트 이상 무작위 비밀 값(운영진 토큰과 패스키 챌린지 서명, 등록 단어 PBKDF2 다이제스트 키).
  - 바꾸면 모든 운영진 세션과 아직 쓰지 않은 등록 단어만 무효가 되고, 등록한 패스키는 공개 열쇠라서 그대로 쓸 수 있어요.
  - 단어를 쓰지 못한 계정만 `hz-server staff reset <아이디>`로 다시 발급하면 돼요.
- `HZ_WEBAUTHN_RP_ID`, `HZ_WEBAUTHN_ORIGINS`: 운영진 패스키의 신뢰 당사자.
  - RP ID는 운영진이 콘솔을 여는 도메인이에요(예: `letters.example.com`, 점이 있는 도메인, `localhost`나 IP 주소는 안 돼요).
  - 출처는 그 도메인이나 하위 도메인의 `https://` 주소를 쉼표로 이어 써요(예: `https://letters.example.com`).
  - 모든 패스키가 RP ID에 묶이므로 나중에 바꾸면 모든 계정을 초기화해야 해요.
- `HZ_MIGRATION_CODE_PEPPER`: 32바이트 이상 무작위 값(`46HZ-XXXX-XXXX` 이전 코드 HMAC-SHA256 다이제스트 키).
  - DB에 저장하지 않으며 바꾸면 기존 이전 코드가 모두 무효가 돼요.
- `HZ_SEAL_SIGNING_KEY`, `HZ_SEAL_PUBLIC_KEYS`: 출처 봉인 열쇠 파일 경로(공개 열쇠 1~2개는 `;`로 구분).
  - 대표 공개 열쇠는 열쇠 PC의 `hz-unseal`이 만든 `public.asc`이고, 고전(재설정 전) 열쇠는 거부해요([출처 봉인과 열쇠 PC](origin-seal.md)).

## 그 밖의 주요 변수

### 저장소

- `HZ_DB_ENGINE`(`embedded` 또는 `postgres`), `HZ_DATABASE_PATH`, `DATABASE_URL`
- PostgreSQL 연결 풀 조정: `DATABASE_POOL_MAX`, `DATABASE_CONNECT_TIMEOUT_MS`, `DATABASE_IDLE_TIMEOUT_MS`
- Compose에서는 `POSTGRES_PASSWORD`, `POSTGRES_USER`, `POSTGRES_DB`, `POSTGRES_IMAGE`를 써서 조합하므로 `POSTGRES_PASSWORD`는 URL-safe 문자만 쓰세요.
- 내장 SQLite로 운영하던 서버를 PostgreSQL로 바꿀 때는 `HZ_DB_ENGINE`만 바꾸지 않아요(빈 데이터베이스로 시작해요). 먼저 [PostgreSQL로 옮기기](maintenance.md)의 `hz-server transfer`로 옮겨요.

### 서버, 쿠키, 프록시

| 변수 | 설명 |
| :--- | :--- |
| `HZ_BIND`, `HZ_SERVER_ID`, `HZ_CORS_ORIGINS` | 듣는 주소, 서버 식별자, 허용 출처 |
| `HZ_COOKIE_SECURE` | HTTPS 뒤에서는 `true` |
| `HZ_CLIENT_IP_HEADER` | `x-forwarded-for`, `cf-connecting-ip`, `x-real-ip`, `none` 가운데 하나 |
| `HZ_CLIENT_PORT_HEADER` | 예: `x-hz-client-port`. 해당 헤더를 덮어쓰는 프록시 뒤에서만 설정 |
| `HZ_SERVER_IP_HEADER` · `HZ_SERVER_PORT_HEADER` | 예: `x-hz-server-ip`, `x-hz-server-port`. 프록시가 접속을 받은 주소와 포트이며 마찬가지로 덮어쓰는 프록시 뒤에서만 설정 |
| `HZ_HTTP_PROTO_HEADER` · `HZ_TLS_VERSION_HEADER` · `HZ_TLS_CIPHER_HEADER` · `HZ_TLS_ECH_HEADER` · `HZ_TLS_GROUP_HEADER` | 예: `x-hz-http-proto`, `x-hz-tls-version`, `x-hz-tls-cipher`, `x-hz-tls-ech`, `x-hz-tls-group`. `/diagnosis` 연결 진단 화면 표시 전용으로 마찬가지로 덮어쓰는 프록시 뒤에서만 설정(키 교환 방식은 46Hz용 Caddy 모듈 필요) |
| `HZ_TRUSTED_PROXIES` | 기본 `127.0.0.0/8,::1`, 운영에서 `/0` 거부 |

### 설정 암호화, MCP, 로그, 시드, ASN

| 변수 | 설명 |
| :--- | :--- |
| `HZ_SETTINGS_ENCRYPTION_KEY` | 32바이트 base64. 없으면 `/admin/settings`의 AI 키가 메모리에만 보관돼요 |
| `HZ_MCP_TOKEN` | 운영 시 32자 이상 |
| `HZ_MCP_ALLOW_LOOPBACK` | 운영 기본 `false` |
| `HZ_ASN_DATA_PATH` | 선택, 기본 `data/ip2asn-combined.tsv`, 비밀 아님, `/diagnosis` 자기 반향 전용 |
| `HZ_LOG_FORMAT`, `HZ_LOG_MAX_FILE_MB`, `RUST_LOG` | 로그 형식, 하루치 로그 파일 크기 한도, 로그 필터(기본값은 `hz-server config describe`) |
| `HZ_SETTINGS_PATH`, `HZ_SETTINGS_OVERRIDE_PATH`, `HZ_TIMEZONE`, `HZ_LOG_DIR`, `HZ_LOG_RETENTION_DAYS`, `HZ_ALLOW_SEED` | 설명은 [`.env.example`](../../.env.example)에 있어요 |

### AI (선택 기능)

- `AI_PROVIDER`(`gemini` | `openai`), `GEMINI_API_KEY`, `GEMINI_MODEL`, `GEMINI_BASE_URL`, `OPENAI_API_KEY`, `OPENAI_BASE_URL`, `OPENAI_MODEL`
- 고른 공급자에 함께 쓰는 이름: `AI_API_KEY`, `AI_BASE_URL`, `AI_MODEL`

### 웹과 Compose 보조

`HZ_SERVER_URL`, `NEXT_PUBLIC_API_BASE_URL`, `NEXT_PUBLIC_APP_URL`, `NEXT_BUILD_MODE`, `HZ_PUBLISH_ADDR`, `HZ_PORT`, `PORT`, `HZ_INDEXER_PORT`, `HZ_INDEXER_CONFIG_DIR`, `HZ_SEAL_KEYS_DIR`

## 없어진 변수

- `ADMIN_PASSCODE`, `MODERATOR_PASSCODE`는 쓰지 않아요. 남아 있으면 경고만 남기고 무시하니 환경 파일에서 지워 주세요.
- `HZ_MCP_ALLOW_LOCAL`은 `HZ_MCP_ALLOW_LOOPBACK`의 옛 이름이에요. 새 이름이 없을 때만 읽으니 이름을 바꿔 주세요.
- 판을 올리며 없어진 변수는 서버를 멈추지 않고 `UNKNOWN_VARIABLE` 경고만 남겨요. 새 `hz-server`의 `config set`은 모르는 변수를 받지 않으니, 프로그램을 바꾸기 전에 옛 `hz-server`의 `config set --stdin`(`{"<변수>": null}`)으로 지워요.

## 서비스 이름

이 코드의 기본 이름은 "46Hz"예요. 서비스를 운영할 때는 여러분의 이름을 정해요(이름과 로고를 쓰는 규칙은 [`TRADEMARK.md`](../../TRADEMARK.md)).

- [`settings.toml`](../../settings.toml)의 `[brand]`나 `/admin/settings`에서 정해요.
- `reading`에 한글 읽기를 적으면 한국어 첫 화면에서 이름 옆에 보여요.
- 화면 문구는 그 이름을 `{brand}` 자리에 넣어 보여 줘요.
- 미리 만들어 두는 화면(제목, 설명, 머리말)에도 그 이름을 넣으려면 웹을 빌드할 때 `NEXT_PUBLIC_HZ_BRAND_NAME` · `_TITLE` · `_TAGLINE` · `_READING`을 주세요([`.env.example`](../../.env.example)).

## 소스 코드 링크

- 서비스의 바닥글은 실행 중인 판의 소스를 가리켜요(`Cargo.toml`의 `repository`, GitHub라면 빌드한 커밋까지).
- 고친 판으로 서비스를 운영한다면 `repository`를 여러분의 저장소로 바꿔 주세요. 이용자가 그 판의 소스를 받을 수 있어야 해요(AGPL 13조).
