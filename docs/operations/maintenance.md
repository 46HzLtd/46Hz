# 백업, 업그레이드, 데이터베이스 이전

백업과 운영 점검, 판을 올릴 때 볼 것, 내장 SQLite에서 PostgreSQL로 한 번 옮기는 방법을 적었어요.

[문서 안내로 돌아가기](../../README.md#문서)

## 백업과 운영 점검

내장 SQLite는 WAL 모드라서 `46hz.db` 파일(과 `-wal`)을 복사하는 것은 백업이 아니에요. `hz-server backup`이 서버가 도는 중에도 일관된 사본을 떠요.

```powershell
# 관리자 권한 PowerShell, 서비스 폴더에서. 데이터베이스와 다른 디스크에 써요
.\hz-server.exe backup --out D:\46hz-backups --env-file C:\46Hz\hz-server.env
# 같은 백업을 뜨고 사본을 다시 읽어 확인한 뒤, 보관 기간(서버의 backupRetentionDays)이 지난 사본을 지워요 (-KeepDays로 기간, -WhatIf로 미리 보기)
.\Backup-Hz46.ps1 -OutDir D:\46hz-backups
# 오프라인 ASN 표를 매달 받는 예약 작업을 SYSTEM으로 등록해요 (-WhatIf로 미리 보기, -RunNow로 바로 한 번, -Unregister로 제거)
.\Register-AsnUpdateTask.ps1 -RunNow
```

- **사본**
  - `<폴더>\46hz-backup-<UTC 시각>.db`와 `sha256sum` 형식의 `<사본>.sha256`이에요.
  - `VACUUM INTO`로 한 읽기 트랜잭션에서 뜬 사본을 한 파일짜리(롤백 저널 모드)로 바꾸고, SQLite 무결성 검사를 통과해야 남겨요.
  - 실행한 계정, Administrators, SYSTEM만 읽을 수 있게 만들어지고, 없던 폴더도 그렇게 만들어요.
  - 이미 있는 파일은 덮어쓰지 않고, 실패하면 사본을 남기지 않아요.
  - 이미 있던 폴더를 다른 사용자도 읽을 수 있거나 사본이 데이터베이스와 같은 드라이브에 있으면 경고해요.
- **출력과 종료 코드**
  - 경로, 크기, SHA-256, 스키마 버전, 시각을 출력하고 `--json`이면 객체 하나(`engine`, `path`, `fileName`, `bytes`, `sha256`, `checksumPath`, `schemaVersion`, `createdAt`, `integrity`, `warnings`)로 내요.
  - 종료 코드는 0 성공, 1 사본 실패(데이터베이스가 없을 때 포함), 2 사용법·설정 오류(환경 파일을 못 읽음, `--out`이 파일, PostgreSQL)예요.
  - 상대 경로 `--out`은 명령을 실행한 폴더 기준이에요.
- **`Backup-Hz46.ps1`**
  - 위 명령을 `--json`으로 부르고, 사본의 크기와 SHA-256을 보고서·`.sha256`과 맞춰 본 뒤에만 그 폴더의 `46hz-backup-<시각>.db`와 `.db.sha256` 중 이름의 시각이 `-KeepDays`(기본: 실행 중인 서버의 `backupRetentionDays`, 읽지 못하면 경고와 함께 30일)보다 오래된 것을 지워요.
  - 가장 새로운 `-KeepCount`개(기본 7개)는 나이와 상관없이 남겨요. 예약 작업이 오래 멈췄다면 보관 기간을 넘긴 사본이 남았는지 손으로 확인해요.
  - 다른 파일과 하위 폴더는 건드리지 않고, 백업이 실패하면 아무것도 지우지 않아요.
  - 종료 코드는 0 성공, 1 백업 실패, 2 설정 문제, 3 옛 사본 일부를 못 지움이에요.
  - Windows PowerShell 5.1과 PowerShell 7에서 돌아요.
- **보관**: 사본에는 가린 본문, 원문·출처 봉인값, 다이제스트가 모두 들어 있어요. 데이터베이스만큼 비공개로 두고, 정해진 삭제가 백업에서도 끝나도록 `backupRetentionDays`(처리방침이 알리는 기간, 기본 30일)가 지나면 지워요(서버 밖에 둔 사본도 같아요). 열쇠와 환경 파일은 사본에 들어가지 않아요.
- **PostgreSQL**: `hz-server backup`은 거절하고(종료 코드 2, 연결 주소는 출력하지 않아요) `pg_dump`를 안내해요. Compose에서는 [Docker와 Compose](docker.md)의 명령을 써요. 내장 데이터베이스를 PostgreSQL로 옮기는 방법은 바로 아래 "PostgreSQL로 옮기기"에 있어요.
- **운영 점검표**
  - [`deploy/windows/CHECKLIST.md`](../../deploy/windows/CHECKLIST.md)에 서버 PC 점검(BIOS·마이크로코드, 인텔 기본 전력 설정, 랜카드 Server 드라이버, OEM 라이선스, ECC 없음 대비, TPM), 서비스 폴더 잠금, 방화벽 80·443(UDP 443은 HTTP/3를 켤 때만), Cloudflare DNS only, Caddy 2.8.0 이상(ECH 헤더는 2.10.0 이상)·접속 로그 끄기·`/diagnosis` 연결 확인, 시각 동기화, DDNS, 봉인 열쇠, 첫 관리자, `HZ_SESSION_SECRET` 교체의 결과, 매일 백업 예약 작업과 복원 연습, 유출 대응(72시간, 30일 게시), 정기 점검 표가 있어요.
  - Windows 릴리스 zip에도 들어 있어요.

## 업그레이드할 때

새 판의 첫 시작이 데이터베이스를 올려요(마이그레이션). 한 번 올린 데이터베이스는 옛 판으로 열 수 없어요.

- **먼저 백업해요**: 위의 `hz-server backup`(PostgreSQL은 `pg_dump`) 사본이 되돌아갈 유일한 길이에요. 되돌리면 백업 뒤에 들어온 글은 잃고, 백업 뒤에 이용자가 지운 편지함과 글은 되살아나요.
  - 운영진 계정도 백업할 때로 돌아가요. 그 뒤에 비활성화한 계정과 바꾸기 전의 세 단어가 되살아나니, 되돌린 다음 비활성화와 초기화를 바로 다시 해요.
- **미리 보기**: `hz-server migrate --dry-run [--env-file <경로>] [--json]`은 데이터베이스를 읽기만 해요.
  - 지금 스키마 버전과 적용할 마이그레이션을 보여 줘요.
  - `migrate`가 끝까지 가지 못할 때는 이유를 알리고 종료 코드 1로 끝나요.
- **없어진 환경 변수**: 프로그램을 바꾸기 전에 옛 `hz-server`로 지워요([설정과 환경 변수](configuration.md)).
- **원문 봉인과 로컬 가림 (스키마 18)**: 스키마 17 이하에서 올리면 기존 미봉인 원문은 `hz-server seal-existing [--env-file <경로>] [--dry-run] [--json]`으로 일괄 봉인·가리기할 수 있어요([출처 봉인과 열쇠 PC](origin-seal.md)).
- **운영진 세 단어 로그인 (스키마 19)**: 패스키 기반 판(스키마 18 이하)에서 올리면 `staff_passkeys` 표가 제거되고, 활성 운영진 계정마다 `hz-server staff reset <아이디>`로 세 단어를 새로 발급해야 해요. 없어진 `HZ_WEBAUTHN_RP_ID`, `HZ_WEBAUTHN_ORIGINS`는 환경 파일에서 지워요.
- **운영진 역할 통합 (스키마 20)**: 기존 상담가 계정도 모더레이터가 돼요. 관리자와 모더레이터 모두 동료 편지 검토와 청소년 상담을 맡을 수 있으니 계정별 권한을 점검하세요.
- **번역 캐시 (스키마 21)**: `content_translations`에 가린 편지와 답장의 번역문을 저장해요. 번역을 켜기 전에 AI 공급자와 처리방침을 확인하세요.
- **익명 만족도 집계 (스키마 22)**: `anonymous_satisfaction_buckets`(UTC 일자·점수별 합산)와 `satisfaction_receipts`(중복 제출 방지)를 추가해요. 편지 본문이나 계정과 연결하지 않아요.
- **본인 기록 요청 (스키마 23)**: 제공 근거에 본인의 요청(`SUBJECT_REQUEST`)을, `origin_records`에 `hold_only` 열을 더해요. 저장된 줄은 바뀌지 않아요. 새 판은 시작하자마자 `moderationLogRetentionMonths`가 지난 검토 이력과 `mailboxRetentionMonths` 넘게 닫혀 있던 빈 편지함을 지우니, 더 오래 두려면 옛 판을 멈춘 뒤, 처음 시작하기 전에 `settings.toml`에 적으세요. 옛 판은 이 두 설정이 있으면 시작하지 않으니 되돌릴 때는 먼저 빼요.
- **인증 앱과 자동 잠금 (스키마 24)**: `staff_accounts`에 인증 앱 열 세 개를, `staff_sessions` 표를 더해요. 올리고 나면 모든 운영진이 한 번 로그아웃되고, 다음 로그인에서 세 단어를 입력한 뒤 인증 앱을 등록해요. 미리 휴대폰에 앱을 설치하고 서버 시각이 맞는지 확인하세요([운영진 계정과 로그인](staff.md), Windows는 [점검표](../../deploy/windows/CHECKLIST.md) 5절). 아무도 로그인하지 않은 동안에는 위기 알림도 오지 않으니, 새 판이 시작하면 적어도 한 사람은 바로 로그인해요. 옛 판은 `settings.toml`에 `idle_lock_minutes`가 있으면 시작하지 않으니 되돌릴 때는 먼저 빼요.
- **AI 사용량 (스키마 25)**: 외부 AI를 부른 횟수, 토큰 수, 비용을 달마다 더하는 `ai_usage_months` 표를 더해요. 한도는 정해져 있지 않으니(`0`) 필요하면 `/admin/settings`의 AI 탭에서 토큰의 값과 함께 정하세요([설정](configuration.md#한-달-한도)). 옛 판은 `settings.toml`에 `[reading]`이나 `[ai]`의 새 값(`monthly_budget_usd`, `input_price_usd`, `output_price_usd`, `max_per_user_daily`)이 있으면 시작하지 않으니 되돌릴 때는 먼저 빼요.
- **콘솔 밖 알림 (스키마 26)**: 알림을 받는 운영진 브라우저(`staff_push_subscriptions`)와 서버의 알림 열쇠 쌍(`staff_push_key`)의 표를 더해요. 열쇠 쌍은 서버가 처음 쓸 때 스스로 만들어요. 알림 스위치를 이미 켜 둔 브라우저는 콘솔을 한 번 열면 이어지고, 아니면 `/admin/account`에서 켜요([운영진 계정과 로그인](staff.md#콘솔을-닫아도-오는-알림)).
- **번호만으로 로그인 (스키마 27)**: 틀린 번호(`staff_wrong_codes`)와 운영진이 로그인한 브라우저(`staff_known_browsers`)의 표를 더해요. 인증 앱을 등록한 운영진은 앱의 번호만으로 로그인해요. 언제나 세 단어도 묻게 하려면 새 판을 시작하기 전에 `settings.toml`에 이미 있는 `[staff]` 아래에 `code_alone = false` 한 줄을 더하거나(`[staff]`를 한 번 더 적으면 서버가 시작하지 않아요. 새 `hz-server config check`로 확인해요), 시작한 뒤 `/admin/settings`의 보안 탭에서 꺼요([운영진 계정과 로그인](staff.md#틀린-번호를-막는-방법)). 올린 직후에는 기억한 브라우저가 없어서, 한 번 로그인할 때까지는 운영진의 브라우저도 처음 보는 브라우저로 세어요. 옛 판은 `settings.toml`에 `code_alone`이나 `code_ban_*`가 있으면 시작하지 않으니 되돌릴 때는 먼저 빼요.
- **Windows Server에서의 순서**: [`deploy/windows/CHECKLIST.md`](../../deploy/windows/CHECKLIST.md) 2절의 "업그레이드"를 따라요.

### 공개 전 판의 데이터베이스 (스키마 16 이하)

이 저장소가 공개되기 전의 판에서 쓰던 데이터베이스를 올릴 때만 해당해요. 아래 마이그레이션은 기록을 옮기거나 지워요.

- **0015**
  - `origin_records`의 `asn`, `asn_name` 값을 비우고 두 열을 지워요.
  - PostgreSQL은 올린 뒤 `VACUUM FULL origin_records`를 한 번 돌려요.
  - 그 전에 받은 답장은 위험도(`replies.risk_level`)가 비어 있어요.
- **0016**
  - 14~17세가 쓴 편지를 상담가 풀로 옮기고, 그 편지에 열려 있던 답장 리스를 알림 없이 끝내요(`EXPIRED`).
  - 이미 제출된 답장은 모더레이터의 결정을 기다려요.
  - SQLite는 `staff_accounts`와 `moderation_events` 두 표를 다시 만들어요(패스키와 검토 기록의 순서는 그대로예요).
- **0017 (봉인 재설정)**
  - 보존 요청이 걸리지 않은 봉인(`SEALED` 출처 기록과 봉인 사본)을 모두 지워요. 지금의 개봉 프로그램은 그 형식을 열지 않아요.
  - 대장에 `MANIFEST`나 `DISC_SHREDDED` 줄이 있으면 마이그레이션이 되돌려져요.
  - `migrate --dry-run`이 지울 봉인 수, 보존 요청으로 남을 수, 막는 대장 줄 수를 먼저 보여 줘요.
- **동의 기록**: 동의 절차가 생기기 전에 만든 편지함은 "내 기록"에 동의 기록이 없다고 표시돼요.
- **없어진 것**: UDP 출처 확인의 환경 변수(`HZ_ORIGIN_PROBE_BIND`, `HZ_ORIGIN_PROBE_HOST`)와 UDP 3478 방화벽 규칙, 서비스 폴더에 남은 `hz-unseal.exe`는 지워요.

## PostgreSQL로 옮기기 (`hz-server transfer`)

내장 SQLite로 운영하던 서버를 PostgreSQL로 바꿀 때 **한 번** 쓰는 명령이에요(서버 관리 앱에는 이전 화면이 없어요). `HZ_DB_ENGINE`만 `postgres`로 바꾸면 서버가 빈 데이터베이스로 시작하니, 그 전에 이 명령으로 모든 줄을 옮겨요. 방향은 내장 → PostgreSQL 하나뿐이고 대상은 **비어 있는** 데이터베이스여야 해요(줄이 있는 데이터베이스에 합치지 않아요).

```powershell
# 관리자 권한 PowerShell, 서비스 폴더에서. 연결 주소는 명령줄로 받지 않고 환경 파일(`--env-file`이 있으면 그 파일만, 없으면 프로세스 환경)의 DATABASE_URL에서만 읽어요
.\hz-server.exe transfer --dry-run --env-file C:\46Hz\hz-server.env   # 검사만 해요: 아무것도 쓰지 않고(스키마도 만들지 않아요) 서버가 도는 중에도 돼요
.\hz-server.exe service stop
.\hz-server.exe transfer --env-file C:\46Hz\hz-server.env             # 복사하고, 원본과 같은지 확인한 뒤에만 커밋해요
```

- **하는 일**
  - 원본 SQLite 파일을 읽기 트랜잭션 하나(같은 스냅숏)로 읽어 32개 테이블의 모든 줄을 PostgreSQL의 트랜잭션 하나에 넣어요.
  - 커밋하기 전에 테이블마다 줄 수와 내용 다이제스트, `INSERT ... RETURNING`으로 확인한 이벤트 테이블의 순서, 제공 대장 사슬의 끝(줄 번호와 해시)이 원본과 같은지, 그동안 원본이 바뀌지 않았는지 확인하고, 하나라도 어긋나면 전부 되돌려요.
  - 그때 대상에는 줄이 하나도 남지 않고(만든 스키마는 남을 수 있어요) 고친 뒤 다시 실행하면 돼요.
  - 원본은 읽기만 해요: `hz-server backup` 사본을 `--from`으로 줘도 `.sha256`이 그대로 맞아요.
  - 서버가 비정상 종료해 `-wal` 파일이 남은 데이터베이스만, 다음 서버 시작 때처럼 SQLite가 그 파일을 본 파일에 합쳐요(줄은 바뀌지 않아요).
- **순서**:
  1. 서버를 이 판으로 올려 한 번 시작해 둬요. 원본의 스키마 버전이 이 `hz-server`가 쓰는 버전이어야 하고, 업그레이드와 이전을 한 번에 하지 않아요.
  2. PostgreSQL에 인코딩이 `UTF8`인 **빈** 데이터베이스와 그 데이터베이스를 소유한 역할을 준비해요. 테이블은 이 명령이 만들어요.
     - 옮기기 전에 서버를 그 데이터베이스로 시작하지 마세요: 서버는 시작하면서 지원 기관 목록 같은 줄을 넣어서, 그 뒤에는 비어 있지 않다고 거절해요(데이터베이스를 다시 만들어야 해요).
     - 다른 PC의 PostgreSQL이면 주소에 `sslmode=verify-full`을 써요(이 연결로 모든 편지가 지나가요).
     - 다른 회사나 다른 나라의 PostgreSQL을 쓰면 처리자와 처리 국가가 바뀌므로 옮기기 **전에** 개인정보 처리방침을 먼저 고쳐야 하고, 권장 구성은 이 서버 PC에 두는 거예요.
     - PostgreSQL 자체 서버 로그에 편지 본문이나 키 값이 남지 않도록 하는 설정(`log_error_verbosity = terse`, `log_statement = 'none'`)과 데이터·로그 폴더 권한 점검은 [`deploy/windows/CHECKLIST.md`](../../deploy/windows/CHECKLIST.md) 9절을 따르세요.
  3. `HZ_DB_ENGINE`은 `embedded`인 채로 `DATABASE_URL`만 `config set --stdin`(또는 서버 관리 앱 Settings의 쓰기 전용 칸)으로 넣어요. 내장 엔진은 이 값을 쓰지 않아서 도는 서버는 달라지지 않아요.
  4. `transfer --dry-run`으로 미리 봐요. 원본(스키마 버전, 무결성, 외래 키, 제공 대장)과 대상(인코딩, 스키마, 비어 있는지)을 검사하고, 원본을 한 번 다 읽어 테이블별 줄 수와 PostgreSQL이 받지 않을 값(U+0000이 든 글 등)이 있는지 알려 줘요.
  5. 서비스를 멈추고 `transfer`를 실행해요. 서버가 응답하는 동안에는 거절해요(복사한 뒤에 쓰인 줄을 잃으니까요).
     - 첫 줄 `transferred <줄 수> rows in 32 tables to PostgreSQL: verified and committed`, `target:`의 `DATABASE_URL` 출처(`environment file` 또는 `process environment`), `register:` 줄(`head: entry <번호> <해시>`, 비어 있으면 `register: empty (0 entries)`)을 확인해요.
  6. `config set --stdin`으로 `HZ_DB_ENGINE=postgres`만 바꿔요(이때 `config set`이 데이터는 옮겨지지 않는다는 경고를 내요). **다른 값은 그대로 둬요.** `HZ_MIGRATION_CODE_PEPPER`, `HZ_SESSION_SECRET`, `HZ_SETTINGS_ENCRYPTION_KEY`, 봉인 열쇠가 달라지면 줄을 모두 옮겼어도 편지함 열쇠, 운영진 로그인, 저장된 설정을 쓸 수 없어요.
  7. 서비스를 시작하고 확인해요: `/api/v1/health`의 `dbEngine`이 `postgres`이고 `schemaVersion`이 그대로인지, `hz-server verify-register`가 5단계의 보고서와 같은 사슬의 끝을 출력하는지(대장이 비어 있으면 보고서는 `register: empty (0 entries)`이고 `verify-register`는 비어 있다고 알려요), `origin stats`의 건수가 같은지, 운영진이 세 단어로 로그인되는지.
- **옮긴 뒤**
  - `hz-server backup`(과 `Backup-Hz46.ps1`)은 PostgreSQL에서 거절하니, 예약해 둔 백업을 `pg_dump`로 바꾸고 복원 연습을 다시 해요.
  - 옛 SQLite 파일은 새 데이터베이스를 믿게 될 때까지만 되돌아갈 길이에요(`HZ_DB_ENGINE`을 `embedded`로 되돌려 시작해요).
  - 되돌리면 바꾼 뒤 PostgreSQL에 쓰인 줄을 잃을 뿐 아니라, 그사이 PostgreSQL에서 지운 편지·편지함, 스케줄러가 지운 만료 기록, 비활성화한 운영진 계정, 바꾼 세 단어, 폐기된 운영진 토큰도 다시 살아나요: 운영진 비활성화와 단어 초기화는 손으로 바로 다시 적용하고(만료된 기록은 스케줄러가 다시 지워요), 되돌린 사실을 운영 기록에 남기며 되돌리기 창은 짧게 두세요.
  - `46hz.db`와 `-wal`, `-shm`, 옛 `46hz-backup-*.db` 사본에는 편지와 봉인값이 그대로 들어 있으니 `backupRetentionDays` 안에 지워요.
- **출력과 종료 코드**
  - 요약 한 줄, 원본(파일과 `-wal`을 합한 `sizeBytes` / `bytes`)과 대상(`urlSource`: `"environment file"` 또는 `"process environment"`), 제공 대장의 끝, 테이블별 줄 수, 검사 목록(`ok` / `FAIL`), 다음에 할 일을 영어로 출력하고, `--json`이면 객체 하나(`dryRun`, `committed`, `source`, `target`, `tables`, `totalRows`, `register`, `checks`, `nextSteps`)로 내요.
  - 연결 주소(호스트, 사용자, 데이터베이스 이름 포함)와 줄의 내용은 어떤 출력에도 나오지 않고, 명령줄에 잘못 넘긴 위치 인자나 URL 모양 인자도 오류 메시지에 되풀이하지 않아요.
  - `--env-file`을 주면 `DATABASE_URL`을 **그 파일에서만** 읽고(프로세스 환경으로 폴백하지 않아요), 없을 때만 프로세스 환경을 봐요.
  - 종료 코드
    - 0: 옮기고 확인함(`--dry-run`은 모든 검사 통과)
    - 1: 검사가 거절했거나 커밋 전 실패(아무것도 커밋하지 않았고, 거절이면 보고서는 그대로 출력해요). 단, `COMMIT` 자체가 오류로 끝난 경우만 커밋 여부를 알 수 없다는 메시지와 함께 1로 끝나니 PostgreSQL을 먼저 확인하고 줄이 있으면 데이터베이스를 지우고 다시 만든 뒤 실행해요.
    - 2: 사용법·설정 오류(`DATABASE_URL` 없음, 환경 파일을 못 읽음, 원본 파일 없음, `HZ_DB_ENGINE`이 이미 `postgres`인데 `--from` 없음)
  - `--from <파일>`은 설정된 내장 데이터베이스 대신 읽을 SQLite 파일이고, 상대 경로는 명령을 실행한 폴더 기준이에요.
- **더 보기**: Windows Server에서의 준비와 점검(PostgreSQL을 루프백에만, 로그 설정과 폴더 권한, 비밀번호가 든 주소 넣기, 백업 작업 바꾸기, 재부팅 뒤 확인)은 [`deploy/windows/CHECKLIST.md`](../../deploy/windows/CHECKLIST.md) 9절의 "PostgreSQL로 옮기기"에, Compose로 옮기는 명령은 [Docker와 Compose](docker.md)에 있어요.
