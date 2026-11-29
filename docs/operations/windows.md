# Windows 서버 운영

Windows 서버에 서비스로 설치하는 방법, 서버 관리 앱, 서버 관리 명령을 적었어요.

[문서 안내로 돌아가기](../../README.md#문서)

## Windows 서비스

Windows Server에서는 패키지를 빌드해 래퍼 없이 Windows 서비스(`NT SERVICE\<이름>` 가상 계정, LocalSystem 아님)로 등록할 수 있어요.

```powershell
# 패키지 빌드: 빌드하는 PC의 Rust 호스트 타깃으로 만들어요(x86_64 PC에서는 x64 zip, Arm64 PC에서는 arm64 zip).
# 릴리스용 x64 zip은 gnullvm 타깃으로 만들어요: npm run package:windows:x64 (llvm-mingw가 PATH에 있어야 해요. 최초 1회 rustup target add x86_64-pc-windows-gnullvm)
# MSVC 타깃으로 만든 실행 파일은 서버에 Visual C++ 런타임(VCRUNTIME140.dll)이 있어야 실행돼요. gnullvm 빌드는 Windows 기본 DLL만 써요.
npm run package:windows
# .NET SDK가 없는 PC에서 서버 관리 앱 없이 빌드
npm run package:windows -- --skip-manager
```

`target/package/46hz-<버전>-windows-<아키텍처>.zip`을 서비스 폴더(예: `C:\46Hz`)에 풀고 [`hz-server.env.example`](../../hz-server.env.example)을 `hz-server.env`로 복사·작성한 뒤 관리자 권한 PowerShell에서 설치하세요. 같은 일을 화면으로 하려면 zip 맨 위의 `Hz46.Mgr.cmd`로 서버 관리 앱을 열고 "First-run setup"을 따라가요(아래 "서버 관리 앱").

```powershell
cd C:\46Hz
.\hz-server.exe seal-signing-key keys\seal-signer.asc
.\hz-server.exe service install --env-file C:\46Hz\hz-server.env
Start-Service hz-server
.\hz-server.exe staff add <아이디> --role admin --name "<표시 이름>" --env-file C:\46Hz\hz-server.env
# 수사기관 요청을 받을 대표 계정 표시 (ADMIN 하나만)
.\hz-server.exe staff representative <아이디> --env-file C:\46Hz\hz-server.env
```

- `service install`은 설정과 봉인 열쇠를 먼저 검증하고 환경 파일·서명 열쇠 읽기 권한을 Administrators, SYSTEM, 서비스 계정으로 제한해요.
- 설치 시점에 `HZ_ASN_DATA_PATH` 파일이 있으면 서비스 읽기 권한도 함께 부여하고(기본 위치인 `data` 폴더는 서비스가 나중에 받은 파일도 읽어요. 다른 폴더에 두면 `icacls <폴더> /grant "NT SERVICE\hz-server:(OI)(RX)"`로 새 파일까지 읽게 해 주세요), `service uninstall`은 데이터와 로그를 남기고 서비스만 제거해요.
- Windows 릴리스 zip에는 운영 스크립트([`Update-AsnData.ps1`](../../scripts/windows/Update-AsnData.ps1), [`Register-AsnUpdateTask.ps1`](../../scripts/windows/Register-AsnUpdateTask.ps1), [`Backup-Hz46.ps1`](../../scripts/windows/Backup-Hz46.ps1))와 운영 점검표([`CHECKLIST.md`](../../deploy/windows/CHECKLIST.md))가 `hz-server.exe` 옆에 함께 들어가며, 실제 TSV 데이터 파일은 포함되지 않아요.
- 서버 관리 앱은 런타임 파일과 함께 `mgr\` 폴더에 들어가고, 맨 위의 `Hz46.Mgr.cmd`가 그 앱을 열어요.
- `SHA256SUMS`에는 `mgr/` 아래 파일도 모두 실려요.
- 봉인 해제 도구 `hz-unseal`은 서버 zip에 들어가지 않아요(열쇠 PC 키트로만 나가요).
- 예전 판에서 올린 서비스 폴더에 남은 `hz-unseal.exe`는 지워요.
- 앞단 HTTPS 프록시로는 같은 서버의 Caddy 2.8.0 이상(ECH 헤더까지 쓰려면 2.10.0 이상, [`deploy/windows/Caddyfile.example`](../../deploy/windows/Caddyfile.example), 접속 주소 평문 로그 제외)을 두고 `hz-server`는 `HZ_BIND=127.0.0.1:4646`만 여는 구성을 권장해요.
- 이 Caddyfile은 방문자의 출발 포트와 요청이 도착한 주소·포트, 그리고 `/diagnosis` 표시 전용 HTTP 프로토콜·TLS 버전·암호 스위트·ECH 여부·키 교환 방식(예: 양자 내성 하이브리드 `X25519MLKEM768`)을 헤더로 덮어써 넘기고, `hz-server.env.example`의 `HZ_CLIENT_PORT_HEADER`, `HZ_SERVER_IP_HEADER`, `HZ_SERVER_PORT_HEADER`, `HZ_HTTP_PROTO_HEADER`, `HZ_TLS_VERSION_HEADER`, `HZ_TLS_CIPHER_HEADER`, `HZ_TLS_ECH_HEADER`, `HZ_TLS_GROUP_HEADER`가 그 헤더를 읽어요.
- **46Hz용 Caddy 빌드**
  - Caddy의 기본 자리표시자에는 키 교환 방식이 없어서, [`deploy/caddy/hztls`](../../deploy/caddy/hztls)의 작은 모듈(`hz_tls_info`, 자리표시자 `{hz.tls.group}`)을 넣은 caddy.exe를 써요.
  - [`deploy/caddy/Build-Caddy.ps1`](../../deploy/caddy/Build-Caddy.ps1)이 xcaddy로 Caddy v2.11.9에 Cloudflare DNS 모듈(ECH)과 이 모듈을 넣어 빌드하고 SHA256을 적어요.
  - 자세한 내용은 [`deploy/caddy/README.md`](../../deploy/caddy/README.md)에 있어요.
- **HTTP/3 (선택)**
  - Windows에서는 `::`에 묶인 QUIC 소켓이 도착 주소를 몰라서, Caddy를 서버 주소에 묶을 때(`default_bind`)만 HTTP/3를 켜요.
  - 주소가 DHCP로 바뀔 수 있으면 패키지의 `Watch-CaddyBind.ps1 -Install`이 5분마다 주소를 확인해 `caddy validate`를 통과한 사본으로만 `default_bind`를 고치고 Caddy를 다시 시작해요.
  - 등록할 때 SYSTEM으로 검사를 한 번 돌려 결과를 보여 줘요(`CHECKLIST.md` 4절).
- 업데이트 시에는 `Stop-Service hz-server`로 멈춘 뒤 바이너리를 교체해요. 백업은 [백업과 운영 점검](maintenance.md)의 `hz-server backup`으로 하고, 데이터베이스 파일을 직접 복사하지 않아요.
- `hz-indexer` 서비스 등록(`.\hz-indexer.exe --config C:\46Hz\indexer\indexer.toml service install`)과 운영 방법은 [`crates/hz-indexer/README.md`](../../crates/hz-indexer/README.md)에 있어요.

## 서버 관리 앱 (`Hz46.Mgr.exe`)

서버 PC에서 아이콘 하나로 `hz-server`와 `hz-indexer`를 관리하고 지켜보는 WinUI 3 앱이에요([`apps/native/mgr`](../../apps/native/mgr)). 운영자 도구라서 화면은 영어만 쓰고, 문구는 앱 자체의 [`Strings/en-US/Resources.resw`](../../apps/native/mgr/Strings/en-US/Resources.resw)에 있어요(이용자·운영진 화면의 `shared/locales` 규칙의 예외). 설정 항목 설명과 검사 메시지는 `hz-server`가 영어로 내려 주는 것을 그대로 보여 줘요.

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

- **지키는 것**
  - 데이터베이스를 직접 열지 않고 설정 규칙도 다시 만들지 않아요.
  - 같은 설치의 `hz-server.exe` · `hz-indexer.exe`(앱 옆, 없으면 한 폴더 위)를 `--json` 명령으로 부르고 결과만 보여 줘요.
  - 비밀 값은 다시 보여 주지 않고 명령줄 인자 대신 표준 입력으로 넘기며, 밖으로 나가는 통신(원격 측정, 업데이트 확인)은 없어요.
  - 웹 콘솔(`/admin/settings`)이 맡는 운영 수치는 다루지 않고 그 콘솔을 여는 버튼만 둬요.
- **권한과 실행**
  - 매니페스트가 관리자 권한을 요구해요(환경 파일은 Administrators · SYSTEM · 서비스만 읽고, 서비스 제어에도 권한이 필요해요).
  - 서버는 Windows 서비스로 돌고 앱은 조종판이라서, 앱을 닫거나 로그아웃해도 서버는 계속 돌아요.
  - Windows Server는 **데스크톱 환경**이어야 하고(Server Core에서는 뜨지 않아요), 운영 서버(Windows Server 2025)에서 뜨는지는 처음 한 번 확인해야 해요.
- **명령줄**: `--tools-dir <폴더>`(프로그램 위치), `--env-file <경로>`(이번 실행의 환경 파일), `--indexer-config <경로>`(이번 실행의 `indexer.toml`), `--preferences <파일>`(기본은 `%LOCALAPPDATA%\46Hz\Hz46.Mgr\preferences.json`; 비밀 값은 들어가지 않아요).
- **배포**
  - `npm run package:windows`가 앱을 자체 포함(.NET과 Windows App SDK 런타임 포함)으로 게시해 zip의 `mgr\` 폴더에 넣고, 맨 위의 `Hz46.Mgr.cmd`가 관리자 권한을 요청하며 앱을 열어요.
  - 단일 파일 게시(`PublishSingleFile`)가 Windows Server에서 안정적으로 뜨는지는 아직 시험하지 않았어요(미결).
  - 확인되기 전까지는 폴더 배치를 써요.
- **검증**
  - `npm run verify:mgr`가 임시 폴더에 `hz-server`와 `hz-indexer`를 띄우고, 앱을 관리자 권한 없이(`__COMPAT_LAYER=RunAsInvoker`, 버린 환경 설정 파일로) 열어 모든 화면을 UI Automation으로 돌며 화면이 프로그램에서 문서를 받았는지와 조작 대상 44×44 이상·이름을 검사해요.
  - 버튼은 누르지 않아요.

## 서버 관리 명령 (서버 관리 앱 `Hz46.Mgr.exe`와 공용)

서버 관리 앱이 부르는 명령을 운영자도 그대로 쓸 수 있어요.

- **출력**: 모든 명령은 사람이 읽는 영어 문장을 내고, `--json`을 붙이면 표준 출력에 JSON 문서 하나만 내요(오류는 표준 오류로만 나가서 `--json` 출력은 문서 하나이거나 비어 있어요).
- **종료 코드**: 0 성공, 1 실패, 2 사용법 오류예요.
  - `config check`와 `hz-indexer config check|write|restore`는 설정이 검사를 통과하지 못하면 보고서를 낸 뒤 1로 끝나요.
  - `transfer`도 검사 하나라도 거절하면 보고서를 낸 뒤 1로 끝나요(커밋 자체의 오류를 빼면 아무것도 커밋하지 않아요; 서버 관리 앱에는 이 명령의 화면이 없어요).
  - `manage status`, `seal status`, `service status`는 서비스가 꺼져 있거나 없어도 그것이 답이라서 0으로 끝나요.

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
.\hz-server.exe transfer --dry-run --env-file C:\46Hz\hz-server.env --json   # 내장 → PostgreSQL 이전을 검사만(아무것도 쓰지 않아요); --dry-run을 빼면 서비스를 멈춘 뒤 한 번 옮겨요 (maintenance.md의 "PostgreSQL로 옮기기", 서버 관리 앱에는 이전 화면이 없어요)
.\hz-indexer.exe --config C:\46Hz\indexer\indexer.toml manage status --json
Get-Content servers.new.toml -Raw | .\hz-indexer.exe --config C:\46Hz\indexer\indexer.toml config write servers --stdin --json
```

- **비밀 값**
  - 세션 비밀, 페퍼, 설정 암호화 열쇠, MCP 토큰, AI 키, `DATABASE_URL`은 명령줄 인자로 받지 않아요.
  - `config set`은 표준 입력의 JSON 객체(`{"이름": "값", "지울 이름": null}`)로 받고, `config generate-secret`은 서버가 직접 만들어 넣어요.
  - `config show`는 설정 여부만, 기록은 지문만 남기고, 어떤 출력과 로그에도 값이 나오지 않아요.
  - `config describe`에 없는 변수도 비밀로 취급해 값을 보여 주지 않아요.
- **환경 파일 고쳐 쓰기**
  - 주석·순서·줄바꿈 형식을 그대로 두고 바뀐 줄만 고쳐요(Windows PowerShell 5.1이 표준 입력 앞에 붙이는 UTF-8 BOM도 받아들여요).
  - 임시 파일에 비공개로 쓴 뒤 `ReplaceFileW`로 바꿔 넣어서 서비스 설치가 준 권한(Administrators, SYSTEM, 서비스 계정 읽기)이 유지돼요.
  - 파일이 없으면 Administrators와 SYSTEM만 열 수 있는 새 파일로 만들어요(처음 설정 마법사).
  - `HZ_SESSION_SECRET`을 바꾸면 모든 운영진 세션과 쓰지 않은 등록 단어가 무효가 되고(패스키는 그대로), 페퍼를 바꾸면 모든 이동 코드가 무효가 되며, `HZ_WEBAUTHN_*`를 바꾸면 등록한 패스키를 못 쓸 수 있고, `HZ_DB_ENGINE`을 `postgres`로 바꾸거나 `postgres` 상태에서 `DATABASE_URL`을 바꾸면 데이터가 자동으로 옮겨지지 않는다는 경고를 함께 내요.
  - 바꾼 값은 서비스를 다시 시작해야 적용돼요(`restartRequired`).
- **설정 기록**
  - `config set`, `generate-secret`, `restore`, `snapshot`, `service start|restart`가 서비스 폴더의 `data\config-history`(`HZ_CONFIG_HISTORY_DIR`로 변경)에 기록해요.
  - 원격 저장소가 없는 표준 Git 저장소(bare)이고 git 프로그램 없이 서버가 직접 쓰며, Administrators와 SYSTEM만 열 수 있어요.
  - 환경 파일은 주석을 빼고 비밀 값을 `set:<SHA-256 앞 8자리>`로 바꾼 사본, `settings.toml`은 그대로, 설정 덮어쓰기 파일은 AI 키를 지문으로 바꿔서, `HZ_CADDYFILE_PATH`가 가리키는 Caddyfile은 그대로, `snapshot`은 웹 콘솔에서 바꾼 운영 수치(유효 설정, AI 키 제외)까지 담아요.
  - 기록 하나에는 시각, Windows 사용자 이름, 바뀐 변수와 파일 이름만 적고 값은 메시지에 쓰지 않아요.
  - `restore`는 비밀이 아닌 값과 `settings.toml`만 되돌리고 비밀은 현재 값을 유지해요.
  - 기록에 실패해도 저장은 그대로 두고 경고만 내요.
  - 일반 Git 도구로도 볼 수 있어요(`git -C data\config-history log -p`; 다른 관리자 계정이면 `git config --global --add safe.directory <경로>`가 필요할 수 있어요).
  - 이 모듈은 압축되지 않은 객체만 읽으므로 `git gc`는 돌리지 마세요(저장소 설정에서 자동 압축을 꺼 두었어요).
- **인덱서**
  - `hz-indexer`도 `manage status`, `service start|stop|restart|status`, `config check|write indexer|servers|history|diff|restore|snapshot`을 같은 규칙으로 가져요.
  - `config write`는 검사를 통과할 때만 파일을 바꾸고(`--dry-run`은 검사만), 기록은 설정 파일 옆 `config-history`에 남겨요.
  - 서명 열쇠 파일은 기록하지 않아요.
- 서버 관리 앱의 경고(시계 동기화는 `w32tm /query /status`, 로그는 `todayLog` 파일)는 앱이 직접 확인해요.
