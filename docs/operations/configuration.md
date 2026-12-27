# 설정과 환경 변수

설정이 어디에서 오는지, 운영에 꼭 필요한 환경 변수가 무엇인지, 서비스 이름과 소스 링크를 어떻게 정하는지 적었어요.

[문서 안내로 돌아가기](../../README.md#문서)

## 설정이 오는 곳

- 설정은 기본값 → [`settings.toml`](../../settings.toml) → `.settings.override.json` → 데이터베이스 `system_settings` 행(`/admin/settings`에서 편집) 순서로 덮어써요.
- 비밀 값은 환경 변수로만 넣어요.
- 서버가 아는 환경 변수 전체(이름, 기본값, 영어 설명)는 `hz-server config describe`가 보여 줘요. 자주 쓰는 변수의 설명은 [`.env.example`](../../.env.example)과 Windows 서비스용 [`hz-server.env.example`](../../hz-server.env.example)에 있어요.

## 운영 모드 필수 변수

`HZ_ENV=production`에서는 아래 값이 누락되거나 기준보다 짧으면 시작을 거부해요. 운영 모드로 시작하면 개발용 운영진 계정을 비활성화해요.

- `HZ_SESSION_SECRET`: 32바이트 이상 무작위 비밀 값(운영진 세션 토큰 서명, 세 단어 PBKDF2 다이제스트와 인증 앱 비밀 키 암호화의 바탕).
  - 바꾸면 모든 운영진 세션과 저장된 모든 운영진 세 단어 다이제스트, 등록된 인증 앱이 무효가 돼요.
  - 교체한 뒤에는 활성 운영진 계정마다 `hz-server staff reset <아이디>`로 새 세 단어를 발급해야 해요([운영진 계정과 로그인](staff.md)).
- `HZ_MIGRATION_CODE_PEPPER`: 32바이트 이상 무작위 값(편지함 열쇠(`46HZ-XXXX-XXXX`)의 HMAC-SHA256 다이제스트 키).
  - DB에 저장하지 않으며 바꾸면 기존 편지함 열쇠가 모두 무효가 돼요.
- `HZ_SEAL_SIGNING_KEY`, `HZ_SEAL_PUBLIC_KEYS`: 출처·원문 봉인 열쇠 파일 경로(공개 열쇠 1~2개는 `;`로 구분).
  - 대표 공개 열쇠는 열쇠 PC의 `hz-unseal`이 만든 `public.asc`이고, 고전(재설정 전) 열쇠는 거부해요([출처 봉인과 열쇠 PC](origin-seal.md)).
- `HZ_PENDING_TEXT_KEY`: 32바이트 base64 AES-256-GCM 열쇠(`HZ_AI_PII_ENABLED=true`인 운영 환경에서 필수, `hz-server config generate-secret HZ_PENDING_TEXT_KEY`로 생성).
  - 로컬 PII 모델이 잠시 응답하지 않을 때 대기열(`mask_state = PENDING`)에 보관하는 본문을 암호화해요([안전 검토](safety.md)).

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

- **1단계 로컬 PII 모델**: `HZ_AI_PII_ENABLED`, `HZ_AI_PII_REQUIRED`, `HZ_AI_PII_BASE_URL`(운영 환경에서는 루프백 전용, 기본 `http://127.0.0.1:9931`), `HZ_AI_PII_API_KEY`, `HZ_AI_PII_MODEL`, `HZ_AI_PII_TIMEOUT_MS`, `HZ_AI_PII_MAX_CONCURRENCY` ([안전 검토](safety.md)).
- **외부 AI 공급자**: `AI_PROVIDER`(`gemini` | `openai` | `bedrock`), `GEMINI_API_KEY`, `GEMINI_MODEL`, `GEMINI_BASE_URL`, `OPENAI_API_KEY`, `OPENAI_BASE_URL`, `OPENAI_MODEL`, `BEDROCK_API_KEY`(또는 `AWS_BEARER_TOKEN_BEDROCK`), `BEDROCK_REGION`(기본 `ap-northeast-2`), `BEDROCK_BASE_URL`, `BEDROCK_MODEL`(기본 `amazon.nova-lite-v1:0`) — 개인정보를 가린 글만 전송해요.
- Bedrock의 기본 모델은 서울 리전에서 부를 수 없어요. `BEDROCK_MODEL`을 정하거나 `/admin/settings`의 AI 탭에서 모델을 골라 주세요. 접두사가 없는 모델(`anthropic.claude-sonnet-5`)은 고른 리전 안에서, `apac.`나 `global.`로 시작하는 모델은 다른 나라에서도 글을 처리해요.
- AWS 계정마다 쓸 수 있는 모델이 달라요. 같은 탭에 키를 넣고 "모델 호출 테스트"를 누르면 저장하기 전에 확인할 수 있어요.
- `AI_PROVIDER`는 설정 화면의 선택보다 먼저예요. 화면에서 고르려면 정하지 마세요(고르기 전에는 `gemini`예요).
- 고른 외부 AI 공급자에 함께 쓰는 이름: `AI_API_KEY`, `AI_BASE_URL`, `AI_MODEL`

#### 한 달 한도

외부 AI에 쓰는 돈의 한도예요. `/admin/settings`의 AI 탭이나 `settings.toml`의 `[ai]`에서 정해요.

- `monthly_budget_usd`: 한 달 한도(달러). `0`(기본)이면 한도가 없어요.
- `input_price_usd`, `output_price_usd`: 입력과 출력 100만 토큰의 값(달러). 공급자의 가격표에서 쓰는 모델과 리전의 값을 찾아 적어요. 한도를 정하려면 둘 다 있어야 해요. 모델이나 리전을 바꾸면 이 값도 바꿔요.
- `max_per_user_daily`: 한 사람이 24시간 동안 AI에 맡길 수 있는 횟수(기본 60). 넘으면 그 사람의 글은 AI 없이 처리해요. 거절하지는 않아요.
- 서버는 부를 때마다 공급자가 알려 준 토큰 수를 세어 달마다 더해요. 누가 불렀는지는 남기지 않아요.
- 달은 공급자의 청구서처럼 UTC로 세요. 한국 시간으로는 1일 오전 9시에 새로 시작해요.
- 한도를 다 쓰면 다음 달까지 AI를 끈 것과 같아요. 편지와 답장은 그대로 오가고, 운영진이 직접 읽고 등급을 정해요([안전 검토](safety.md)). 운영 대시보드가 언제까지인지 알려 주고, 한도를 올려 저장하면 바로 풀려요.
- 한도에 닿을 때 이미 보낸 호출은 끝까지 가요. 그래서 한두 번 부른 값만큼 넘을 수 있어요.
- 금액은 적어 둔 값으로 셈해요. 세금은 들어 있지 않고 청구서와 조금 다를 수 있으니, 공급자의 콘솔에도 예산 알림을 걸어 두세요.

### 웹과 Compose 보조

`HZ_SERVER_URL`, `NEXT_PUBLIC_API_BASE_URL`, `NEXT_PUBLIC_APP_URL`, `NEXT_BUILD_MODE`, `HZ_PUBLISH_ADDR`, `HZ_PORT`, `PORT`, `HZ_INDEXER_PORT`, `HZ_INDEXER_CONFIG_DIR`, `HZ_SEAL_KEYS_DIR`

## 없어진 변수

- `ADMIN_PASSCODE`, `MODERATOR_PASSCODE`, `HZ_WEBAUTHN_RP_ID`, `HZ_WEBAUTHN_ORIGINS`는 쓰지 않아요. 남아 있으면 경고만 남기고 무시하니 환경 파일에서 지워 주세요.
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
