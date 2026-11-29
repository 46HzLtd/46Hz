# hz-indexer

네이티브 클라이언트(.NET MAUI Android 앱, WinUI 3 Windows 앱)를 위한 서버 디렉터리입니다.

클라이언트에는 인덱서 주소와 고정(pin)한 Ed25519 공개 키가 빌드 시점에 들어갑니다. 클라이언트는 인덱서에 어떤
46Hz 서버가 있고 상태가 어떤지 묻고, 사용자가 하나를 고르면 그 뒤로는 해당 hz-server와 **직접** 통신하며 그 서버를
기억합니다. 인덱서는 운영자가 정한 서버 메타데이터와 점검 결과만 전달합니다. 사용자 데이터를 받거나 저장하지 않으며,
클라이언트 주소를 로그에 남기지 않습니다.

```
client ──GET /api/v1/servers?locale=..──▶ hz-indexer ──GET /api/v1/health──▶ hz-server (각 서버)
   │◀──── 서명된 목록 (name, status, url) ───┘
   └──────────── 실제 트래픽 전부 ────────────────────────────────────────▶ 선택한 hz-server
```

## 실행 (Running)

실제 운영 설정과 개인 키는 **소스 체크아웃 밖**에 두세요(저장소의 `.gitignore`는 루트의 `indexer.toml`·`servers.toml`과 `*.pk8`·`*.pem`만 무시하므로, 그것에 기대지 마세요).
예를 들어 `/etc/46hz/`(Windows에서는 `C:\ProgramData\46hz\`)에 둡니다.

```sh
mkdir -p /etc/46hz && cd /etc/46hz
hz-indexer keygen /etc/46hz/indexer.pk8   # 한 번만: 고정할 base64url 공개 키를 출력합니다
cp <checkout>/indexer.example.toml indexer.toml   # signing_key_file = "/etc/46hz/indexer.pk8"로 설정합니다
cp <checkout>/servers.example.toml servers.toml
hz-indexer check-config                   # 설정, 서버 파일, 키를 검증합니다
hz-indexer                                # = hz-indexer serve
```

`keygen`은 키가 git 작업 트리 안에 만들어지면 경고하고, `serve`와 `check-config`는 다른 계정이 키를 읽을 수 있으면
경고합니다. 키, `indexer.toml`, 운영용 `servers.toml`은 절대 커밋하지 마세요.

옵션: `--config <path>`(없으면 `$HZ_INDEXER_CONFIG`, 그것도 없으면 `./indexer.toml`. 이 마지막 암묵적 기본값만 파일이
없어도 됩니다). 로깅: `HZ_INDEXER_LOG`(또는 `RUST_LOG`, 기본 `info`), `HZ_INDEXER_LOG_FORMAT=json`, 파일 로그는
`log_dir`과 `log_retention_days`. 소켓 주소를 출력할 수 있는 대상(`axum::serve`)은 필터와 상관없이 꺼집니다.
Ctrl-C, SIGTERM(Unix), 콘솔 닫기/종료(Windows)로 정상 종료합니다.

### Windows 서비스

래퍼 없이 Windows 서비스로 등록합니다. 관리자 권한 PowerShell에서 실행하세요.

```powershell
.\hz-indexer.exe --config C:\46Hz\indexer\indexer.toml service install   # 기본 이름 hz-indexer, --name으로 변경
Start-Service hz-indexer
.\hz-indexer.exe service uninstall                                          # 멈추고 제거(설정, 키, 로그는 남김)
```

- `install`은 `check-config`와 같은 검증을 설정 파일 폴더에서 실행하고, 실패하면 아무것도 등록하지 않습니다.
- 서비스는 가상 계정 `NT SERVICE\<이름>`으로 실행되고, 자동(지연된 시작)으로 시작하며, 실패하면 10초, 30초, 60초 뒤에
  다시 시작합니다. 작업 폴더는 설정 파일의 폴더이므로 상대 경로의 의미가 그대로입니다.
- `install`이 그 계정에 설정 폴더, `indexer.toml`, `servers_file`, `signing_key_file` 읽기 권한과 로그 폴더 쓰기
  권한을 줍니다. 키는 소유자 전용이므로 이 권한이 없으면 서비스가 키를 읽지 못합니다.
- 서비스에는 콘솔이 없으므로 `log_dir`이 없으면 설정 옆 `logs`에 일별 로그 파일을 씁니다.
- 중지 요청이나 시스템 종료 전 알림을 받으면 연결을 정리하고 끝납니다.

서비스 제어와 설정 관리 명령(`service start|stop|restart|status`, `manage status`, `config check|write|history|diff|restore|snapshot`, 모두 `--json` 지원)은 서버 관리 앱 `Hz46.Mgr.exe`가 부르는 것과 같은 명령입니다. 쓰는 법과 Windows Server 배포(서비스, 서버 관리 명령)는 [`docs/operations/windows.md`](../../docs/operations/windows.md)에 있습니다. 앞단 프록시는 `deploy/windows/Caddyfile.example`과 `deploy/windows/CHECKLIST.md`에, 백업은 [`docs/operations/maintenance.md`](../../docs/operations/maintenance.md)에 있습니다.

## 설정 (`indexer.toml`)

모든 키는 `HZ_INDEXER_<KEY>`(예: `HZ_INDEXER_BIND`)로 덮어쓸 수 있습니다. `signing_key_file`과 `key_id`는 빈 값을
주면 파일의 값을 지웁니다. 모르는 키는 거부합니다. 상대 경로는 작업 디렉터리를 기준으로 해석합니다.

| 키 | 기본값 | 규칙 |
|---|---|---|
| `name` | `46hz-indexer` | 출력 가능한 문자 1~64자. 응답에 `indexer.name`으로 표시 |
| `bind` | `0.0.0.0:4647` | `ip:port` |
| `servers_file` | `./servers.toml` | 시작할 때 존재하고 유효해야 함 |
| `probe_interval_seconds` | `30` | 1..=3600 |
| `probe_timeout_ms` | `3000` | 100..=60000 (본문까지 포함한 점검 전체) |
| `degraded_latency_ms` | `1500` | 1..=`probe_timeout_ms` |
| `max_concurrent_probes` | `16` | 1..=256 |
| `signing_key_file` | 없음 | PKCS#8 Ed25519, DER 또는 PEM. 없으면 서명 없는 응답 |
| `key_id` | `ed25519-<hex of sha256(pubkey)[..8]>` | `[A-Za-z0-9._-]{1,64}`. `signing_key_file`이 있어야 함 |
| `cache_ttl_seconds` | `probe_interval_seconds` | 0..=86400. `ttlSeconds`와 `Cache-Control: public, max-age`에 사용 |
| `rate_limit_requests` | `120` | 창마다 클라이언트 IP별 요청 수. `0`이면 끔 |
| `rate_limit_window_seconds` | `60` | 1..=3600 |
| `client_ip_header` | `none` | `none`(소켓 상대 주소. 기본 `bind`처럼 직접 노출할 때 알맞음) \| `x-forwarded-for`(마지막 헤더 줄의 **가장 오른쪽** 항목, 즉 신뢰하는 리버스 프록시 하나가 덧붙인 값. 그 왼쪽에 클라이언트가 넣은 항목은 무시) \| `cf-connecting-ip` \| `x-real-ip` — 직접 관리하는 프록시가 그 헤더를 설정할 때만 고르세요 |
| `max_connections` | `1024` | 열린 클라이언트 연결 수 1..=65536. 넘는 클라이언트는 listen 백로그에서 대기 |
| `log_dir` | 없음(표준 출력) | 이 폴더에 `hz-indexer.<YYYY-MM-DD>.log`(UTC 날짜)를 날마다 새로 씀. 빈 값이면 파일 값을 지움. Windows 서비스는 없으면 설정 옆 `logs` |
| `log_retention_days` | `14` | 1..=3650. 오늘을 포함해 보관할 로그 파일 일수 |

Windows 경로는 TOML에서 작은따옴표(`'C:\46Hz\indexer\logs'`)나 슬래시로 쓰세요. 큰따옴표 안의 백슬래시는 이스케이프로
해석됩니다.

## 서버 파일 (`servers.toml`)

```toml
[[server]]
id = "kr-seoul-1"              # [a-z0-9-]{1,64}, 고유. 서버의 HZ_SERVER_ID와 같아야 합니다
url = "https://seoul.46hz.kr"  # http(s) 오리진: 경로·쿼리·프래그먼트·자격 증명 없음. 고유
region = "KR"                  # "KR" | "CN"만 (위기 지원 범위)
enabled = true                 # 선택 (기본 true). false면 점검하지 않고 목록에서도 뺍니다
tags = ["official"]            # 선택, [a-z0-9-]{1,32}, 최대 16개, 고유
[server.name]                  # ko_KR 필수, en_US / zh_CN 선택, 80자 이하
ko_KR = "서울 1"
en_US = "Seoul 1"
[server.description]           # 선택. 있으면 ko_KR 필수, 280자 이하
ko_KR = "기본 서버예요."
```

URL은 오리진으로 정규화합니다(`HTTPS://Seoul.46hz.kr:443/` → `https://seoul.46hz.kr`). 서버는 최대 1000개, 파일은
1 MiB까지입니다.

**핫 리로드**: 점검 주기를 시작할 때마다 파일의 수정 시각과 크기를 지난번에 읽은 값과 비교합니다. 바뀐 파일이
유효하면 목록을 교체합니다(URL이 그대로인 id는 점검 기록을 유지합니다). 바뀐 파일이 유효하지 않거나 삭제되었으면
오류로 한 번 기록하고, 다음 변경이 있을 때까지 이전 목록을 계속 씁니다. 다음 경우에도 이전 목록을 유지합니다.

- 서비스 중인 서버가 있는데 **서버가 하나도 없는** 파일. 0바이트이거나 주석뿐인 파일은 거의 항상 잘린 저장입니다.
  디렉터리에서 모든 서버를 빼려면 서버마다 `enabled = false`를 설정하세요(빈 파일은 시작할 때만 받아들입니다).
- **쓰는 도중**에 읽힌 파일. 읽는 동안 크기나 수정 시각이 바뀌었거나, 크기보다 적은 바이트가 도착한 경우이며, 다음
  주기에 다시 읽습니다.

파일은 1 MiB 이하의 일반 파일이어야 합니다(FIFO와 장치 파일은 거부하고, 읽는 양에도 상한이 있습니다). **원자적으로
저장하세요**: 옆에 임시 파일을 쓴 다음 `servers.toml` 위로 이름을 바꿉니다(`mv`, `Move-Item -Force`, 대부분의 배포
도구). 파일을 비운 뒤 다시 쓰는 방식(`>`, `Set-Content`, 일부 편집기)은 반쯤 쓰인 상태로 읽힐 수 있습니다. 두
`[[server]]` 블록 사이에서 잘린 파일은 더 짧은 목록과 구별할 수 없습니다.

## 점검 (Probing)

주기마다 인덱서는 활성화된 각 서버에 `GET {url}/api/v1/health`를 보냅니다. 동시에 최대 `max_concurrent_probes`개,
매번 새 연결, 프록시 없음, 리디렉션은 따라가지 않음, 본문 상한 64 KiB이며, 교환 전체에 `probe_timeout_ms`를
적용합니다.

| 상태 | 조건 |
|---|---|
| `ONLINE` | 2xx JSON, `service == "46hz-server"`, `status == "ok"`, 지연 시간 <= `degraded_latency_ms` |
| `DEGRADED` | 연결되는 46Hz 서버지만 `status != "ok"`이거나 기준보다 느림 |
| `OFFLINE` | 연결 오류, 시간 초과, 2xx가 아닌 응답(3xx 포함), 잘못된 JSON, 너무 큰 본문, 다른 `service` |

서버마다 추적하는 값:

- `latencyMs`: 오프라인이면 null.
- `version`, `dbEngine`, `schemaVersion`: 마지막으로 보고된 값. 오프라인 동안에도 유지하며, 짧은 ASCII 토큰과 정수만
  전달합니다.
- `serverIdMatches`: health의 `serverId`와 설정한 id가 같은지. `serverId`가 없거나 `null`일 때만 `null`이며, 유효한
  id가 아닌 값(문자열이 아님, 빈 값, 공백, 비 ASCII, 64바이트 초과)을 포함해 그 밖의 값은 모두 `false`입니다.
  불일치는 기록하지만 상태는 바꾸지 않습니다.
- `lastCheckedAt`, `lastOnlineAt`(마지막 `ONLINE`/`DEGRADED` 점검), `consecutiveFailures`(연속 `OFFLINE` 점검 수).

첫 점검은 시작할 때 실행됩니다. 그것이 끝날 때까지 `/api/v1/health`는 `503 {"status":"starting"}`으로,
`/api/v1/servers*`는 `Retry-After: 1`과 함께 `503 {"error":{"code":"NOT_READY"}}`로 응답합니다.

## API

모두 JSON, camelCase, 밀리초까지 담은 RFC 3339 UTC 시각입니다. `GET`/`HEAD`만 받습니다. CORS는 허용적입니다(`*`,
`X-Hz-Signature`와 `Retry-After`를 노출). 모든 응답에 `X-Content-Type-Options`, `X-Frame-Options: DENY`,
`Referrer-Policy: no-referrer`, `Permissions-Policy`,
`Content-Security-Policy: default-src 'none'; frame-ancestors 'none'`, HSTS,
`Cross-Origin-Resource-Policy: cross-origin`이 붙습니다. 오류는 다음 형태입니다.

```json
{"error":{"code":"NOT_FOUND"},"path":"/api/v1/servers/kr-jeju-1","generatedAt":"2026-11-03T09:30:00.123Z"}
```

`code`는 `NOT_FOUND` | `NOT_READY` | `RATE_LIMITED` | `INTERNAL`이고, `path`는 쿼리를 뺀 요청 경로 그대로,
`generatedAt`은 응답 시각입니다. 오류는 `Cache-Control: no-store`로 보내므로, 오류에 대한 서명은 그 시각의 그
경로만 보증합니다.

`GET /api/v1/servers?locale=ko_KR` (`Cache-Control: public, max-age=<ttl>`):

```json
{
  "indexer": { "name": "46hz-indexer", "version": "1.0.0" },
  "generatedAt": "2026-11-03T09:30:00.000Z",
  "ttlSeconds": 30,
  "locale": "en_US",
  "servers": [{
    "id": "kr-seoul-1",
    "name": "Seoul 1",
    "names": { "ko_KR": "서울 1", "en_US": "Seoul 1" },
    "description": "Primary server.",
    "url": "https://seoul.46hz.kr",
    "region": "KR",
    "tags": ["official"],
    "status": "ONLINE",
    "latencyMs": 42,
    "version": "1.0.0",
    "dbEngine": "postgres",
    "schemaVersion": 17,
    "serverIdMatches": true,
    "consecutiveFailures": 0,
    "lastCheckedAt": "2026-11-03T09:29:58.120Z",
    "lastOnlineAt": "2026-11-03T09:29:58.120Z"
  }]
}
```

- 순서: 지연 시간 순 `ONLINE`, 그다음 지연 시간 순 `DEGRADED`, 그다음 `OFFLINE`이며, 같으면 `id` 순입니다. 비활성
  서버는 빠집니다. 한 점검 회차는 항상 바이트까지 같은 본문을 냅니다(`generatedAt`은 회차가 끝난 시각).
- `locale`: 기본 하위 태그(`ko`, `en-GB`, `zh-Hans-CN`, ...)로 맞추고, 그 밖의 값은 `ko_KR`이 됩니다.
  `name`/`description`은 결정된 로캘을 쓰고, 없으면 `ko_KR`로 대체합니다. 서버에 설명이 없으면 `description`을
  생략하며, `names`에는 설정된 모든 번역이 들어 있습니다.

`GET /api/v1/servers/{id}?locale=..` → 같은 봉투에 `servers` 대신 `"server": {..}`가 들어갑니다. 모르는 id나 비활성
id는 404 `NOT_FOUND`입니다.

`GET /api/v1/health` (`no-store`, 서명 없음) →
`{"status":"ok","service":"46hz-indexer","name","version","ready":true,"uptimeSeconds","generatedAt","servers":{"total","online","degraded","offline"},"signing":true,"keyId"}`.

`GET /api/v1/keys` (서명 없음, 진단 전용. 클라이언트는 키를 고정해야 하며 절대 이 응답으로 받아 오지 않습니다) →
`{"keys":[{"keyId","alg":"ed25519","publicKey":"<base64url>"}]}` (서명을 끄면 빈 목록).

**레이트 리밋**: 클라이언트 IP별 슬라이딩 윈도 카운터(IPv6는 /64 단위)이며 메모리에만 둡니다. 한도를 넘으면
`429 RATE_LIMITED`와 함께 `Retry-After`를 돌려줍니다. 이 값은 슬라이딩 추정치가 다음 요청을 받아 줄 때까지의 초(올림)
이므로, 정확히 그만큼 기다린 클라이언트는 통과합니다. 주소는 절대 기록하지 않으며, 접근 로그(debug 수준)에는 메서드,
경로, 상태, 소요 시간만 남깁니다.

**연결**: HTTP/1.1입니다.

- 요청 헤드는 연결이 열린 뒤(keep-alive 연결에서는 이전 응답 뒤) 10초 안에 모두 도착해야 합니다. 그래서 유휴 연결과
  조금씩 보내는(slowloris) 연결은 닫힙니다.
- 헤드는 16 KiB까지입니다.
- 동시 연결은 최대 `max_connections`개이며, 넘는 클라이언트는 백로그에서 기다립니다.
- 5분이 지난 연결은 현재 요청을 마친 뒤 닫힙니다.
- 종료할 때는 새 연결을 받지 않고, 진행 중인 요청을 최대 10초 기다립니다.

리버스 프록시 뒤에 둘 때는 프록시에도 자체 클라이언트 시간 제한과 연결 상한을 두세요.

## 서명 (Signing)

`signing_key_file`을 설정하면 모든 `/api/v1/servers*` 응답(오류 포함)에 다음 헤더가 붙습니다.

```
X-Hz-Signature: keyid=<key id>; alg=ed25519; sig=<base64url without padding>
```

`sig`는 **응답 본문의 정확한 바이트**에 대한 Ed25519 서명입니다.

`hz-indexer keygen <out.pk8>`은 새 PKCS#8 v2 DER 키를 쓰고, 표준 출력에는 base64url 공개 키만 출력합니다(키 id와
안내는 표준 오류로). 기존 파일은 덮어쓰지 않으며, 파일을 소유자 전용으로 만듭니다.

- Unix: 모드 0600.
- Windows: 파일을 배타적으로 연 뒤, 키 바이트를 쓰기 전에 현재 사용자만 접근할 수 있는 보호된(상속하지 않는) DACL을
  적용합니다.
- 다른 계정이 서비스를 실행한다면 그 계정에 읽기 권한을 명시적으로 주세요(Windows:
  `icacls <key> /grant:r "<account>:R"`, Unix: `chown`). `hz-indexer service install`은 서비스 계정에 이 권한을
  직접 줍니다.

Everyone/Users(Windows)나 group/others(Unix)가 읽을 수 있는 키를 불러오면 경고를 기록하고, `check-config`도 그
경고를 출력합니다. OpenSSL로 만든 키도 쓸 수 있습니다(`openssl genpkey -algorithm ed25519 -out indexer.pem` 후
`chmod 600` 또는 `icacls indexer.pem /inheritance:r /grant:r "%USERNAME%:F"`).

헤더 해석 규칙(C# 클라이언트는 `hz_indexer::signing::verify_signature`를 그대로 따릅니다):

- `;`로 나누고, 각 부분의 앞뒤 공백을 지운 뒤, 첫 `=`에서 나눕니다.
- `keyid`, `alg`, `sig`는 각각 정확히 한 번 나와야 합니다. 모르는 매개변수는 무시합니다.
- `alg`는 정확히 `ed25519`, `keyid`는 `[A-Za-z0-9._-]{1,64}`, `sig`는 패딩 없는 base64url로서 디코딩하면 64바이트여야
  합니다.
- JSON을 해석하기 전에, 고정한 32바이트 공개 키로 검증하세요.

키 교체: 이전 키와 새 키를 모두 고정한(`keyid`로 선택) 클라이언트를 먼저 배포한 다음, 인덱서를 새 키로 바꿉니다.

## 클라이언트 흐름 (Client flow, 네이티브 앱)

1. **저장된 서버 먼저.** 앱을 시작할 때 이전에 고른 서버가 있으면 그 서버의 `GET {url}/api/v1/health`를 직접
   호출합니다. `service == "46hz-server"`로 응답하고 `serverId`(null이 아닐 때)가 저장된 id와 같으면 연결하며,
   인덱서에는 아예 묻지 않습니다.
2. **아니면 인덱서에 묻습니다**(빌드 때 정한 주소): `GET /api/v1/servers?locale=<UI 로캘>`.
3. 고정한 키로 원본 본문 바이트에 대한 `X-Hz-Signature`를 **검증합니다**. 다음은 거부합니다.
   - 서명이 없거나 잘못된 응답.
   - 너무 먼 미래이거나 클라이언트의 신선도 한도보다 오래된 `generatedAt`(재전송된 목록).
   - `/servers/{id}`에서 요청한 것과 다른 `id`.
   - 오류 응답에서 요청한 경로와 다른 `path`(또는 오래된 `generatedAt`).

   서명이 없거나 거부된 오류는 믿을 수 없으므로 나중에 다시 시도합니다. `404` 한 번 때문에 저장된 서버를 잊지
   마세요. 새로 검증한 디렉터리에 그 서버가 더 이상 없고, 그 서버 자체의 health 확인도 실패할 때만 지웁니다.
4. `name`(이미 지역화됨), `status`, `latencyMs`, `region`을 **보여 줍니다**. `ONLINE`을 먼저 제시하고 `DEGRADED`는
   허용하며 `OFFLINE`은 흐리게 표시합니다. `region`은 위기 지원 범위(KR 또는 CN 핫라인만)를 정하는 데 씁니다.
5. 고른 `url`에 **직접 연결하고**, 1단계처럼 health를 확인한 뒤 `{id, url, names}`를 기억합니다. 나중에 서명된
   목록에서 저장된 `id`가 새 `url`로 나오면 갱신합니다.
6. 목록을 새로 고칠 때 `ttlSeconds` / `Cache-Control`을 지키고, `429`나 `503`이면 `Retry-After` 뒤에 다시
   시도합니다(정확히 그만큼 기다리면 충분합니다).

## 테스트 (Tests)

`cargo test -p hz-indexer`가 확인하는 항목:

- 설정·서버 파일 검증(모든 규칙)과 읽기 상한.
- 핫 리로드: 유효하지 않은 수정, 비운 파일, 잘린 파일, 쓰는 도중의 수정.
- 로컬 가짜 health 서버를 상대로 한 점검 분류: online, degraded, slow, HTTP 500/404, 리디렉션, 다른 service, 잘못되거나
  너무 큰 본문, 닫힌 포트, 시간 초과.
- `serverIdMatches`(유효하지 않은 id 포함), 정렬, 비활성 서버, 로캘 대체.
- 서명: 왕복, 변조, 잘못된 키, 경로와 시각에 묶인 서명된 오류.
- 바이너리를 통한 keygen(Unix와 Windows의 소유자 전용 권한, git 작업 트리 경고)과 check-config.
- 레이트 리밋: 정확한 `Retry-After`, 가장 오른쪽 `X-Forwarded-For`, 소켓 상대 주소 기본값.
- 준비 상태, CORS와 보안 헤더.
- 실제 TCP 클라이언트를 상대로 한 수락 루프: 유휴·slowloris 연결, 연결 상한, 연결 수명, 종료 대기.
- 종단 간 서명 실행.
- 어떤 로그 필터에서도 클라이언트 주소가 기록되지 않음을 증명하는 로그 캡처(라우터와 실제 리스너).
