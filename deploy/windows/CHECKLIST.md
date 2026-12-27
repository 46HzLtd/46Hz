# 46Hz Windows 서버 운영 점검표

Windows Server 한 대에서 같은 PC의 Caddy 뒤에 `hz-server` 서비스를 두고 규칙대로 운영하기 위한 점검표예요. 처음 서버를 열 때는 1절부터 차례로 하고, 연 뒤에는 맨 아래 정기 점검 표를 따라요.

- 명령은 모두 **관리자 권한 PowerShell**에서 실행해요. 서비스 폴더는 `C:\46Hz`, Caddy 폴더는 `C:\Caddy`라고 가정해요.
- 이 점검표와 스크립트(`Backup-Hz46.ps1`, `Register-AsnUpdateTask.ps1`, `Update-AsnData.ps1`, `Watch-CaddyBind.ps1`)는 Windows 릴리스 zip에 `hz-server.exe`와 함께 들어 있어요.
- 서버 관리 앱도 들어 있어요. zip 맨 위의 `Hz46.Mgr.cmd`가 `mgr\Hz46.Mgr.exe`를 관리자 권한으로 열어요(한국어·영어 지원, 아래 메뉴 이름은 영어 기준). 여러 절의 명령은 앱 화면으로도 할 수 있어서 "앱에서" 줄로 적어 두었어요. 앱은 같은 폴더의 `hz-server.exe`와 `hz-indexer.exe`를 부를 뿐이라 결과는 명령과 같아요.
- 법 해석이 들어간 항목(11절)은 변호사 확인 전이에요.

## 1. 서버 PC (가정용 PC에 Windows Server를 올린 경우)

- [ ] BIOS를 메인보드 제조사의 최신판으로 올렸어요. CPU 마이크로코드는 BIOS에 함께 들어 있어요. 인텔 13·14세대 코어라면 안정성 문제를 고친 마이크로코드(0x12B 이후)가 든 판인지 릴리스 노트에서 확인해요.
  - 확인: `Get-CimInstance Win32_BIOS | Select-Object Manufacturer, SMBIOSBIOSVersion, ReleaseDate`
- [ ] BIOS의 전력 설정을 인텔 기본값(Intel Default Settings)으로 두었어요. 보드가 기본으로 켜 두는 "무제한" 전력 한도와 자동 오버클록은 꺼요. 메모리도 XMP·EXPO를 끄고 기본 속도로 둬요.
- [ ] 정전 뒤 전원이 돌아오면 PC가 스스로 켜져요(BIOS의 Restore on AC Power Loss를 Power On으로). Windows는 잠자기에 들지 않아요.
  ```powershell
  powercfg /change standby-timeout-ac 0
  powercfg /change hibernate-timeout-ac 0
  ```
- [ ] 랜카드 드라이버가 Windows Server를 지원하는 판이에요. 가정용 랜카드 중에는 일반 드라이버가 Server에 설치되지 않는 것이 있어요. 제조사의 Server용 드라이버를 쓰고, 없으면 Server를 지원하는 랜카드를 따로 달아요.
  - 확인: `Get-NetAdapter | Select-Object Name, InterfaceDescription, DriverVersion, DriverDate, LinkSpeed`
- [ ] OEM 라이선스는 처음 설치한 그 PC에 묶여요. 다른 PC로 옮기거나 메인보드를 바꾸면 새 라이선스가 필요해요. 라이선스 증서와 구입 영수증을 보관하고, 두 번째 서버를 쓰면 그 PC 몫을 따로 마련해요.
- [ ] ECC 메모리가 없다는 전제로 대비했어요. 메모리 오류는 데이터베이스를 조용히 망가뜨릴 수 있어요.
  - 설치 직후 메모리 검사를 하룻밤 돌려요(`mdsched.exe` 또는 MemTest86).
  - 매일 백업(9절)이 사본마다 SQLite 무결성 검사를 해요. 백업이 무결성 검사 실패로 끝나면(종료 코드 1) 옛 사본을 지우지 말고, 서버를 멈춘 채 데이터베이스를 확인해요.
  - 매달 `.\hz-server.exe verify-register --env-file C:\46Hz\hz-server.env`로 제공 대장의 해시 사슬을 확인해요.
- [ ] TPM을 확인해 적어 두었어요: `Get-Tpm`, `tpmtool getdeviceinformation`(TPM 2.0인지, 제조사와 펌웨어). 지원 알고리즘은 제조사 자료에서 확인해요(보통 RSA와 ECC P-256이고 Ed25519는 없어요). 서버 서명 열쇠를 TPM이나 다른 하드웨어에 두는 일은 아직 구현하지 않은 선택 항목이에요.
- [ ] 시스템 드라이브와 백업 드라이브를 BitLocker로 암호화했어요(`Install-WindowsFeature BitLocker -IncludeAllSubFeature -IncludeManagementTools -Restart`). 편지는 민감한 내용일 수 있으니 PC나 디스크를 잃어도 읽히지 않게 해요. 복구 키는 서버 밖 오프라인에 보관해요.
- [ ] 서버 관리 앱을 쓸 거라면 Windows Server를 **데스크톱 환경**(Desktop Experience)으로 설치했어요. Server Core에서는 앱이 뜨지 않아요(명령으로만 운영해요). 처음 한 번 `Hz46.Mgr.cmd`로 앱이 뜨는지 확인해요.

## 2. 서비스 폴더와 설치

- [ ] **서비스 폴더를 Administrators와 SYSTEM만 바꿀 수 있게 잠갔어요.** `C:\` 바로 아래 만든 폴더에는 기본으로 일반 사용자(Users 또는 Authenticated Users)도 파일을 만들거나 고칠 수 있어요. 그러면 누구나 프로그램 옆에 파일을 심거나 설정을 바꿀 수 있고, SYSTEM으로 도는 예약 작업(9·10절)이 그 폴더의 스크립트를 실행하면 PC를 통째로 넘겨주게 돼요.
  ```powershell
  icacls C:\46Hz /inheritance:r /grant:r "*S-1-5-32-544:(OI)(CI)F" "*S-1-5-18:(OI)(CI)F"
  ```
  서비스 계정의 권한은 `service install`이 따로 더해요. 설치가 "can be modified by ordinary users" 경고를 내면 이 단계를 다시 해요. `Register-AsnUpdateTask.ps1`도 이 폴더를 다른 계정이 바꿀 수 있으면 등록을 거절해요.
- [ ] zip 안의 `46hz-<버전>-windows-<arch>` 폴더 **안에 든 파일과 폴더**를 `C:\46Hz`로 옮겼어요. zip을 `C:\46Hz`에 그대로 풀면 `C:\46Hz\46hz-<버전>-windows-<arch>\` 아래에 생겨서, 이 점검표의 경로(`C:\46Hz\hz-server.exe`, `C:\46Hz\Backup-Hz46.ps1` 등)가 맞지 않아요.
  ```powershell
  Expand-Archive .\46hz-<버전>-windows-x64.zip -DestinationPath $env:TEMP\46hz-new
  Copy-Item "$env:TEMP\46hz-new\46hz-<버전>-windows-x64\*" C:\46Hz -Recurse
  Test-Path C:\46Hz\hz-server.exe
  ```
- [ ] `hz-server.env.example`을 `hz-server.env`로 복사해 채웠어요. `HZ_ENV=production`이고, 비밀 값은 파일 머리말의 `New-Secret`으로 만들었어요.
- [ ] 페퍼(`HZ_MIGRATION_CODE_PEPPER`)와 `HZ_SESSION_SECRET`의 사본을 서버 밖 오프라인에 보관해요. 메신저나 메일에 남기지 않아요.
- [ ] 운영(`HZ_ENV=production`)이면 설치 **전에** 6절의 첫 두 단계(서버 서명 열쇠 만들기, 대표의 공개 열쇠 두기)를 먼저 했어요. 설치가 열쇠를 읽어 확인하고, 열쇠가 없거나 만료됐거나 고전(재설정 전) 열쇠면 설치를 거절해요.
- [ ] 서비스를 설치하고 시작했어요.
  ```powershell
  cd C:\46Hz
  .\hz-server.exe service install --env-file C:\46Hz\hz-server.env
  .\hz-server.exe service start
  Invoke-RestMethod http://127.0.0.1:4646/api/v1/health
  ```
  `service start`는 서버가 설정을 읽고 데이터베이스를 준비해 포트를 열 때까지 기다려요. 그 사이 실패하면 시작 실패로 알려 줘요(로그는 `C:\46Hz\logs`). 시작할 때마다 서비스 계정에 필요한 파일 권한도 다시 줘요.
  - 앱에서: "First-run setup"이 환경 파일과 비밀 값 만들기, 봉인 열쇠, 주소·포트, 서비스 등록과 시작, 첫 관리자(7절)를 차례로 해요. 비밀 값은 서버가 직접 만들어 넣고 화면에 나오지 않아요. 그 뒤 "Overview"의 경고가 비어 있는지 봐요.
  - 앱에서 환경 파일을 바꿀 때는 "Settings"를 써요. 저장 전에 운영 검사를 돌리고, 저장한 값은 서비스를 다시 시작해야 적용돼요. 바뀐 내용은 "Configuration history"에 남아요(비밀 값은 지문만).
- [ ] `hz-indexer`도 운영한다면 `indexer.toml`과 servers 파일을 두고 서비스로 설치했어요(`.\hz-indexer.exe --config C:\46Hz\indexer\indexer.toml service install`). 서명 열쇠 파일(`*.pk8`)은 어디에도 복사하지 않아요. 다른 사용자가 읽을 수 있으면 `hz-indexer config check`가 경고해요.
  - 앱에서: "Indexer"에서 서비스를 시작·중지하고, 두 파일을 고쳐 "Check"로 검사한 뒤 "Save"로 저장해요. `indexer.toml`을 저장하면 서비스를 다시 시작해야 하고, servers 파일은 실행 중인 인덱서가 스스로 다시 읽어요. 실행 중인 인덱서가 설정과 다른 열쇠로 서명하면 경고가 떠요.

### 업그레이드

새 버전으로 바꿀 때예요. 데이터베이스는 새 버전의 첫 시작이 올려요(마이그레이션). 한 번 올린 데이터베이스는 옛 버전으로 열 수 없으니, 백업이 되돌아갈 유일한 길이에요.

1. [ ] 새 zip을 임시 폴더에 풀어요(위의 `Expand-Archive`처럼). 새 판의 `CHECKLIST.md`와 릴리스 노트를 먼저 읽어요.
2. [ ] 지금 백업해요: `C:\46Hz\Backup-Hz46.ps1 -OutDir D:\46hz-backups`(종료 코드 0을 확인해요).
3. [ ] 서비스를 멈춰요: `C:\46Hz\hz-server.exe service stop`(인덱서도 쓰면 `C:\46Hz\hz-indexer.exe service stop`). 서버 관리 앱은 닫아요.
4. [ ] 새 폴더에서 프로그램과 스크립트만 `C:\46Hz`로 복사해요: `*.exe`, `*.ps1`, `Hz46.Mgr.cmd`, `mgr\` 폴더, `CHECKLIST.md`, `*.example`, `*.example.toml`, 라이선스 파일, `SHA256SUMS`. `mgr\`는 옛 폴더를 먼저 지우고(`Remove-Item -Recurse C:\46Hz\mgr`) 새로 복사해요. 덮어쓰기만 하면 옛 런타임 파일이 남아요. **`hz-server.env`, `settings.toml`, `data\`, `keys\`, `logs\`, 인덱서 설정은 덮어쓰지 않아요.** 새 `settings.toml`에 바뀐 것이 있으면 릴리스 노트를 보고 손으로 옮겨요. 새 판이 요구하거나 더하는 환경 변수(예: 연결 진단용 `HZ_HTTP_PROTO_HEADER=x-hz-http-proto`, `HZ_TLS_VERSION_HEADER=x-hz-tls-version`, `HZ_TLS_CIPHER_HEADER=x-hz-tls-cipher`, `HZ_TLS_ECH_HEADER=x-hz-tls-ech`, 키 교환 방식용 `HZ_TLS_GROUP_HEADER=x-hz-tls-group`)도 이때 **새 `hz-server.exe`**(`.\hz-server.exe config set --env-file C:\46Hz\hz-server.env --stdin` 또는 `Hz46.Mgr` Settings; 옛 바이너리는 새 변수를 몰라서 거절해요)로 넣고, `.\hz-server.exe config check --env-file C:\46Hz\hz-server.env`로 확인해요. `C:\Caddy\Caddyfile`의 사이트 블록에도 새 줄(`Caddyfile.example` 참고: ECH는 Caddy 2.10 이상, 키 교환 방식은 `hz_tls_info` 한 줄과 `header_up X-Hz-Tls-Group {hz.tls.group}`이고 46Hz용 caddy.exe가 있어야 해요, 4절)을 손으로 더한 뒤 `Restart-Service caddy`로 다시 시작해요.
   - 새 판에서 없어진 변수는 새 바이너리가 모르는 변수라서 `config set`이 거절해요. 프로그램을 바꾸기 **전에 옛** `hz-server.exe`의 `config set --stdin`에 `{"<변수>": null}`을 넣어 지워요(남아 있어도 서버는 시작하고 `UNKNOWN_VARIABLE` 경고만 남겨요).
   - 새 판의 zip에 없는 프로그램은 지워요.
   - 마이그레이션이 기록을 지우는 판은 시작하기 전에 `.\hz-server.exe migrate --dry-run --env-file C:\46Hz\hz-server.env`로 무엇을 지우고 무엇이 남는지 먼저 봐요. 데이터베이스를 읽기만 하고, 마이그레이션을 막는 대장 줄이 있으면 알려 줘요.
5. [ ] 시작해요: `C:\46Hz\hz-server.exe service start`. 데이터베이스를 올리는 동안 기다렸다가, 실패하면 시작 실패로 알려 줘요.
6. [ ] 확인해요: `Invoke-RestMethod http://127.0.0.1:4646/api/v1/health`의 `version`과 `schemaVersion`, 관리 앱 "Overview"의 경고, 관리자 화면, `https://<도메인>/diagnosis`의 HTTP 프로토콜·TLS 버전·암호화 스위트·키 교환 방식·ECH·도착 주소와 `C:\Caddy\logs\caddy.log`에 `remote_ip`가 없는지.
7. [ ] 문제가 있으면 되돌려요: 서비스를 멈추고, 옛 zip의 프로그램을 다시 복사하고, 2단계의 백업으로 데이터베이스를 복원해요(9절의 실제 복원 순서). 옛 버전은 모르는 설정이 있으면 시작하지 않으니, `settings.toml`에 새 버전의 설정을 적었다면 먼저 빼요. 백업 뒤에 들어온 편지와 기록은 잃고, 백업 뒤에 이용자가 지운 편지함과 글은 되살아나요. 운영진 계정도 백업할 때로 돌아가서, 그 뒤에 비활성화한 계정과 바꾸기 전의 세 단어가 되살아나요: 비활성화와 초기화를 바로 다시 해요. 그래서 되돌릴지는 빨리 정해요.

새 판의 `hz-server.exe`를 옛 서비스가 도는 동안 미리 써 봐도 돼요(예: `staff list`). 데이터베이스가 다른 버전이면 바꾸지 않고 거절해요.
## 3. 네트워크

- [ ] 방화벽: 들어오는 연결은 TCP 80과 443만 Caddy에 열었어요. `hz-server`의 4646은 열지 않아요(루프백에서만 들어요).
  ```powershell
  New-NetFirewallRule -DisplayName "46Hz Caddy HTTP" -Direction Inbound -Protocol TCP -LocalPort 80 -Program C:\Caddy\caddy.exe -Action Allow
  New-NetFirewallRule -DisplayName "46Hz Caddy HTTPS" -Direction Inbound -Protocol TCP -LocalPort 443 -Program C:\Caddy\caddy.exe -Action Allow
  ```
  - UDP 443(HTTP/3)은 HTTP/3를 켤 때만 열어요(4절의 "HTTP/3 켜기"). Windows에서는 `::`에서 듣는 QUIC 소켓이 요청이 어느 주소로 왔는지 몰라서, 그대로 켜면 HTTP/3로 낸 편지가 도착 주소 없이 봉인돼요(2026-11-21 운영에서 `/diagnosis`로 확인). Caddy를 서버의 정확한 주소에 묶으면(`default_bind`) HTTP/3에서도 도착 주소가 잡혀요(2026-11-22 운영에서 확인). 그때 여는 규칙이에요.
    ```powershell
    New-NetFirewallRule -DisplayName "46Hz Caddy HTTP/3" -Direction Inbound -Protocol UDP -LocalPort 443 -Program C:\Caddy\caddy.exe -Action Allow
    ```
    이미 만들어 둔 규칙이 꺼져 있으면 `Enable-NetFirewallRule -DisplayName "46Hz Caddy HTTP/3"`로 켜고, HTTP/3를 끌 때는 `Disable-NetFirewallRule`로 다시 꺼요.
  - `hz-server.exe`에는 UDP 포트를 열지 않아요. Caddy의 TCP 80·443과 UDP 443 규칙은 그대로 둬요.
    ```powershell
    Get-NetFirewallRule -Direction Inbound | Where-Object { ($_ | Get-NetFirewallPortFilter).LocalPort -contains '3478' } | Format-Table DisplayName, Enabled
    Remove-NetFirewallRule -DisplayName "<위에서 찾은 이름>"
    ```
  - 원격 데스크톱(3389)은 인터넷에 열지 않아요.
  - 확인: `Get-NetFirewallRule -Direction Inbound -Enabled True -Action Allow | Format-Table DisplayName, Profile`
- [ ] Cloudflare: 도메인의 A·AAAA 레코드를 **DNS only**(회색 구름)로 두었어요. 프록시(주황 구름)를 켜면 Cloudflare가 HTTPS를 풀어 편지 내용이 그곳을 거치고, 서버는 방문자 대신 Cloudflare의 주소를 봐요. `cf-connecting-ip` 헤더는 쓰지 않아요(DNS only에서는 방문자가 직접 보낼 수 있어요).
- [ ] 고정 IP가 아니면 DDNS를 설정했어요. Cloudflare API 토큰에는 그 영역의 DNS 편집 권한만 주고(Zone, DNS, Edit, 해당 영역만), 관리자만 읽는 곳에 둬요. 주소가 바뀐 뒤 바깥(휴대전화 데이터 등)에서 사이트가 열리는지 확인해요. HTTP/3를 켰다면(4절) 주소 감시 작업이 Caddy의 `default_bind`도 새 주소로 바꿔요.

## 4. Caddy

- [ ] Caddy가 2.8.0 이상이에요(`{http.request.local.*}` 도착 주소), ECH 헤더(`{http.request.tls.ech}`)까지 쓰려면 **2.10.0 이상**이에요: `C:\Caddy\caddy.exe version`. 낮은 판은 도착 주소나 ECH 헤더를 채우지 않아요.
- [ ] caddy.exe는 46Hz용 빌드예요. 저장소의 `deploy\caddy\Build-Caddy.ps1`이 Caddy v2.11.9에 Cloudflare DNS 모듈(ECH)과 46Hz 키 교환 모듈(`hz_tls_info`, `/diagnosis`의 키 교환 방식)을 넣어 만들고 SHA256을 함께 적어요(방법은 `deploy\caddy\README.md`). 서버에 놓은 뒤 `C:\Caddy\caddy.exe list-modules --skip-standard`에 `dns.providers.cloudflare`와 `http.handlers.hz_tls_info`가 모두 나와요. **Caddy를 올릴 때도 이 스크립트로 만든 파일을 써요.** 공식 caddy.exe로 바꾸면 Cloudflare 모듈이 없어서 `dns` 줄 때문에, 키 교환 모듈이 없어서 `hz_tls_info` 줄 때문에 시작하지 못해요. 공식 파일을 꼭 써야 한다면 `Caddyfile.example`의 설명대로 `hz_tls_info` 한 줄만 빼요(`header_up X-Hz-Tls-Group` 줄은 두어요).
- [ ] Caddyfile은 패키지의 `Caddyfile.example`로 만들었어요. 관리 API가 꺼져 있고, 사이트 블록 맨 위에 `hz_tls_info`가, `reverse_proxy` 안에 `header_up` 여덟 줄(클라이언트 포트 1줄, 도착 주소·포트 2줄, 연결 진단용 프로토콜·TLS·암호·ECH·키 교환 5줄)이 있고, Caddy 서비스는 LocalService 계정으로 돌아요.
- [ ] `C:\Caddy` 폴더를 Administrators와 SYSTEM만 바꿀 수 있게 잠갔어요(Caddy 서비스 계정 LocalService는 읽기만, `logs`는 쓰기도). 누구나 `caddy.exe`나 Caddyfile을 바꿀 수 있으면 웹 서버를 통째로 넘겨주게 되고, SYSTEM으로 도는 주소 감시 작업(아래)은 잠기지 않은 폴더에서 등록과 실행을 거절해요.
  ```powershell
  icacls C:\Caddy /inheritance:r /grant:r "*S-1-5-32-544:(OI)(CI)F" "*S-1-5-18:(OI)(CI)F" "*S-1-5-19:(OI)(CI)RX"
  icacls C:\Caddy\logs /grant "*S-1-5-19:(OI)(CI)M"
  ```
  ECH 토큰이 든 `C:\Caddy\secrets`는 따로 잠근 그대로 둬요(`Caddyfile.example`의 ECH 설명).
- [ ] 접속 로그가 꺼져 있어요. 사이트 블록에 `log` 지시어가 없고, 실행 로그는 `http.log.error`, `http.stdlib`, `http.handlers.reverse_proxy`를 뺀 WARN 수준이에요. 마지막 것은 방문자가 실시간 알림 스트림을 닫을 때 `remote_ip`가 든 경고를 남겨요(2026-11-21 운영에서 발견).
- [ ] 한 번 확인했어요: `Stop-Service hz-server` 뒤 사이트를 열어 502를 보고 `Start-Service hz-server`로 되돌린 다음, `https://<도메인>/diagnosis`에서 HTTP 버전·TLS 버전·암호화 스위트·ECH·내 주소를 확인하고 아래 명령이 아무것도 출력하지 않아요(`/diagnosis`는 `no-store` 응답으로 본인에게만 보여 주고 저장하거나 로그에 남기지 않아요).
  ```powershell
  Select-String -Path C:\Caddy\logs\caddy.log -Pattern remote_ip
  ```
  같은 화면 "연결·프로토콜·암호화"의 "TLS 키 교환 방식" 줄에 `X25519MLKEM768` 같은 값이 나오면 46Hz용 caddy.exe와 `HZ_TLS_GROUP_HEADER`가 맞게 들어간 거예요. "전달되지 않음"이면 `hz_tls_info` 줄, `header_up X-Hz-Tls-Group` 줄, `hz-server.env`의 변수를 차례로 확인해요.

### HTTP/3 켜기 (선택)

HTTP/3는 `Caddyfile.example`에서 꺼져 있어요(`protocols h1 h2`). Windows에서 `::`에 묶인 QUIC 소켓은 요청이 도착한 주소를 몰라서, Caddy를 서버의 정확한 주소에 묶어야(`default_bind`) HTTP/3로 낸 편지에도 도착 주소가 봉인돼요. `default_bind`는 TCP 80·443을 포함한 모든 리스너를 그 주소에만 묶어요. 그래서 주소가 DHCP로 바뀌면 Caddy가 아예 듣지 못하니, 주소 감시 작업을 함께 둬요. 대표의 결정(2026-11-22)으로 운영 서버는 DHCP 주소 그대로 감시 작업과 함께 켜요.

- [ ] 전역 옵션에 `default_bind <서버의 IPv4 주소>`를 넣고(`Caddyfile.example`의 주석 줄) `protocols h1 h2 h3`로 바꿨어요. 사이트에 AAAA 레코드가 있으면 그 IPv6 주소도 같은 줄에 적어요. 이 IPv6 주소는 바뀌지 않는 고정 주소여야 해요. 감시 작업은 IPv4 주소만 따라 바꾸고 IPv6 주소는 감시하지 않아서, IPv6 주소가 바뀌면 Caddy가 듣지 못해요. 지금 주소는 `Get-NetIPConfiguration | Where-Object IPv4DefaultGateway | Select-Object -ExpandProperty IPv4Address`로 봐요.
- [ ] 방화벽 규칙 `46Hz Caddy HTTP/3`(UDP 443)을 열었어요(3절).
- [ ] Cloudflare에서 사이트 이름마다 HTTPS 레코드에 `alpn="h3,h2"`를 넣었어요. ECH를 쓰면 Caddy가 만든 HTTPS 레코드가 이미 있으니 그 레코드를 고쳐서 `ech=` 값은 그대로 두고 alpn만 더해요. Caddy는 새 ECH 열쇠를 낼 때(30일마다)만 alpn을 다시 쓰고 그때도 HTTP/3가 켜져 있으면 h3를 넣어요. 레코드가 없어도 브라우저는 `Alt-Svc` 응답 헤더를 보고 다음 연결부터 HTTP/3를 써요.
- [ ] Caddy 서비스를 지연 시작으로 두고, 멈추면 다시 시작하게 했어요. 부팅 직후 주소를 받기 전에 Caddy가 먼저 뜨면 그 주소에 묶지 못하고 멈춰요.
  ```powershell
  sc.exe config caddy start= delayed-auto
  sc.exe failure caddy reset= 86400 actions= restart/60000/restart/60000/restart/60000
  sc.exe failureflag caddy 1
  ```
- [ ] 주소 감시 작업을 등록했어요. `C:\46Hz\Watch-CaddyBind.ps1`이 부팅 1분 뒤와 5분마다 SYSTEM으로 돌면서 `default_bind`의 주소가 아직 이 PC의 주소인지 봐요.
  - 주소가 그대로인데 Caddy 서비스가 멈춰 있으면(예: 지난번 재시작 실패) 시작해요. 사용 안 함(Disabled)으로 둔 서비스는 건드리지 않아요.
  - 주소가 바뀌었으면 기본 경로(default route)를 가진 네트워크의 IPv4 주소로 그 줄을 고친 **사본**을 Caddyfile 옆에 만들어 `caddy validate`로 검사해요. ZeroTier·Tailscale·WireGuard 같은 오버레이/VPN 어댑터와 더미 기본 경로는 자동으로 건너뛰고(공인 `default_bind`는 사설 IP로 바뀌지 않아요), `-InterfaceAlias Ethernet`으로 특정 인터페이스를 고정할 수도 있어요. 검사를 통과해야만 사본을 Caddyfile 자리에 한 번에 바꿔 넣고(바뀌기 전 파일은 `C:\Caddy\Caddyfile.bind-watch-backup`에 그대로 남아요) Caddy를 다시 시작해요. 검사에 실패하면 사본만 지우고 Caddyfile과 Caddy는 그대로 둬요.
  - 바꾸거나 시작하거나 검사할 때마다 `C:\Caddy\bind-watch.log`에 시각, 주소, 결과를 한 줄 남겨요(방문자 정보는 없어요).
  ```powershell
  C:\46Hz\Watch-CaddyBind.ps1 -WhatIf     # 지금 바꿀 것이 있는지 보기만 해요
  C:\46Hz\Watch-CaddyBind.ps1 -Install    # 작업 \46Hz\Caddy bind watch와 \46Hz\Caddy bind watch check 등록, 검사 한 번 실행
  Get-ScheduledTaskInfo -TaskPath '\46Hz\' -TaskName 'Caddy bind watch'         # LastTaskResult
  Get-ScheduledTaskInfo -TaskPath '\46Hz\' -TaskName 'Caddy bind watch check'   # 검사 결과
  ```
  `LastTaskResult`는 0(할 일 없음, 바꿈, 멈춘 Caddy를 시작함), 1(검사, 파일 바꾸기, 재시작이나 시작 실패), 2(설정 문제: Caddyfile·caddy.exe·서비스가 없거나 `default_bind` 줄이 분명하지 않거나 다른 계정이 바꿀 수 있는 파일), 3(아직 주소 없음)이에요. 작업을 지울 때는 `-Uninstall`이에요(두 작업을 모두 지워요).
- [ ] `-Install` 뒤에 검사 결과를 확인했어요. `-Install`은 검사 작업(`Watch-CaddyBind.ps1 -Check`)을 SYSTEM으로 한 번 돌려, 주소가 멀쩡할 때 SYSTEM이 지금 Caddyfile을 `caddy validate`로 검사할 수 있는지 미리 봐요. "The check passed (LastTaskResult 0)"가 나와야 해요. 실패하면(LastTaskResult 1) `C:\Caddy\bind-watch.log`의 마지막 줄을 보고 Caddyfile이나 caddy.exe를 고친 뒤 다시 돌려요. 검사 작업은 부팅할 때마다(2분 뒤)도 돌아요. caddy.exe를 바꾸거나 Caddyfile을 고친 뒤에도 다시 돌려요.
  ```powershell
  Start-ScheduledTask -TaskPath '\46Hz\' -TaskName 'Caddy bind watch check'
  Get-ScheduledTaskInfo -TaskPath '\46Hz\' -TaskName 'Caddy bind watch check' | Select-Object LastRunTime, LastTaskResult
  ```
- [ ] 일부러 Caddy를 멈출 때(caddy.exe 교체 등)는 감시 작업을 먼저 꺼요. 켜 둔 채면 5분 안에 감시 작업이 멈춘 Caddy를 다시 시작해요.
  ```powershell
  Disable-ScheduledTask -TaskPath '\46Hz\' -TaskName 'Caddy bind watch'
  # ... 작업이 끝나면
  Enable-ScheduledTask -TaskPath '\46Hz\' -TaskName 'Caddy bind watch'
  ```
- [ ] 바깥(휴대전화 데이터 등)에서 `https://<도메인>/diagnosis`를 열어 "서버가 받은 HTTP 프로토콜"이 HTTP/3이고 도착 주소가 서버 주소인지 확인했어요. 첫 방문은 HTTP/2일 수 있어요. 새로고침하면 HTTP/3로 바뀌어요.

## 5. 시각 동기화

- [ ] 시각이 맞아요. 출처 기록, 제공 대장, 스태프 접속 기록의 시각은 증거가 되고, 처음 발급한 세 단어의 만료도 시각을 따라요. 운영진이 입력하는 인증 앱 번호도 시각으로 만들어요. 서버의 시각이 휴대폰보다 5초 넘게 느리거나 30초 넘게 빠르면 맞는 번호도 거절되기 시작하고, 거절된 번호는 틀린 번호로 세어요.
  ```powershell
  w32tm /config /manualpeerlist:"time.windows.com,0x8" /syncfromflags:manual /update
  Restart-Service w32time
  w32tm /resync
  w32tm /query /status
  w32tm /stripchart /computer:time.windows.com /samples:3 /dataonly
  ```
  `stripchart`가 보여 주는 오차가 1초 안이면 돼요. 다른 NTP 서버를 써도 괜찮아요.
  - 앱에서: 시계가 동기화되지 않으면 "Overview" 맨 위에 경고가 떠요(`w32tm /query /status`를 읽어요).
- [ ] 보안 시간 시드(Secure Time Seeding)를 껐어요. 켜져 있으면 Windows가 TLS 연결에서 읽은 시각으로 시계를 몇 달씩 옮겨 놓는 일이 있어요.
  ```powershell
  reg add HKLM\SYSTEM\CurrentControlSet\Services\W32Time\Config /v UtilizeSslTimeData /t REG_DWORD /d 0 /f
  Restart-Service w32time
  ```
  시계가 갑자기 앞으로 뛰어도 서버는 출처 기록, 봉인 사본, 세션, 스태프 접속 기록을 앞당겨 지우지 않고 보존 요청도 끝내지 않아요. 지우는 기준 시각을 데이터베이스에 따로 적어 두어서, 다시 시작해도 한 번에 7일 넘게 따라가지 않아요. 로그 파일도 하루 넘게 앞당겨 지우지 않아요. 이때 서버 로그에 "the system clock jumped ahead" 또는 "further past the last kept time" 경고가 매시간 남으니, 먼저 시계를 바로잡아요. 서버가 오래 꺼져 있었던 경우처럼 시계가 맞는데도 경고가 계속되면, 기록이 조금 더 오래 남을 뿐이고 다시 시작할 때마다 7일씩 따라잡아요. 지연 배달은 지금 시계를 따라가요. 백업 스크립트도 가장 새 사본 7개는 날짜와 상관없이 남겨요.

## 6. 봉인 열쇠

- [ ] 서버 서명 열쇠를 서버에서 만들었어요(이미 있는 파일은 덮어쓰지 않아요). 출력된 지문을 적어 둬요.
  ```powershell
  .\hz-server.exe seal-signing-key keys\seal-signer.asc
  ```
  공개 쪽 `keys\seal-signer.public.asc`는 대표의 열쇠 PC로 옮겨요(묶음을 열 때 `hz-unseal bundle-info`·`open --bundle`이 서버 서명을 확인하는 데 써요). 서명 열쇠는 서명만 하고 아무것도 열지 못하며, `service install`과 `hz-server service start|restart`가 서비스만 읽게 잠가요. 2절에서 이미 만들었다면 이 단계는 건너뛰어요.
- [ ] 대표의 공개 열쇠를 `keys\representative.asc`에 두고 확인했어요. 이 파일은 대표가 열쇠 PC에서 `hz-unseal`(열쇠 PC 앱 `Hz46.Unseal`)로 만든 `public.asc`예요. 서버는 순수 양자 내성 v4 열쇠(FIPS 205 SLH-DSA-SHAKE-256s 루트 + FIPS 203 ML-KEM-1024 암호화)만 받고 고전·혼합 OpenPGP 열쇠는 거부해요. 그러면 설치와 시작이 멈춰요. 출력된 대표 열쇠 지문(64자리 SHA-256)이 대표의 지문 카드(손으로 옮겨 적은 값)와 같아요. 열쇠가 두 개면 `;`로 이어 `HZ_SEAL_PUBLIC_KEYS`에 적어요.
  ```powershell
  .\hz-server.exe seal status --env-file C:\46Hz\hz-server.env
  ```
  `hz-unseal`은 서버 zip에 들어 있지 않아요(열쇠 PC 키트에만 있어요). 예전 판에서 올린 서비스 폴더에 `hz-unseal.exe`가 남아 있으면 지워요.
- [ ] **여는 열쇠(대표의 비밀 열쇠)는 서버에 두지 않아요.** 서버로 복사하지 않고, 메일이나 메신저로 보내지 않아요. 서버도 비밀 열쇠가 든 파일은 받지 않아요. 열쇠는 대표가 인터넷과 떨어진 열쇠 PC에서 열쇠 PC 키트(`npm run package:keypc`, 안내 `GUIDE-ko.txt`)로 만들고, 사본을 어디에 어떻게 보관할지는 운영하는 곳에서 미리 정해 글로 남겨 두세요.
- [ ] 첫 편지가 들어온 뒤 봉인 실패가 없는지, 열쇠 지문과 만료일이 맞는지 확인했어요. 이 명령은 기록 수만 세고 아무것도 열지 않아요.
  ```powershell
  .\hz-server.exe origin stats --env-file C:\46Hz\hz-server.env
  ```
  대표의 열쇠 PC에서는 열쇠 PC 앱이 시작할 때마다 `hz-unseal selftest`로 봉인 도구를 시험하고, 앱의 "연습"(`hz-unseal practice`)으로 두 USB 사본이 열리는지 확인해요.
  - 앱에서: "Seal and records"가 열쇠 지문과 만료일, 봉인 상태별 건수, 보관 개월 수를 보여 줘요. 이 앱에도 봉인을 여는 기능은 없어요. 봉인 실패와 곧 만료되는 열쇠는 "Overview" 경고로도 떠요.

## 7. 첫 관리자와 대표 계정

- [ ] 첫 관리자를 만들었어요. 로그인 단어 세 개는 이때 한 번만 보여요. 본인에게 직접(종이 등으로) 건네고 메신저에 남기지 않아요. 새로 발급한 세 단어는 `[staff] enrollment_days`(기본 7일) 안에 한 번 로그인해야 활성화되고, 한 번 로그인한 뒤에는 만료 없이 계속 쓰여요.
  ```powershell
  .\hz-server.exe staff add <아이디> --role admin --name "<표시 이름>" --env-file C:\46Hz\hz-server.env
  ```
  - 앱에서: "Staff"(또는 "First-run setup"의 첫 관리자 단계)에서 만들어요. 세 단어는 대화상자에 한 번만 나오고 복사할 수 없어요. 저장되지도 않아요.
- [ ] 단어를 받은 사람이 `https://<도메인>/admin`(예: `https://letters.example.com/admin`)을 열고 아이디 없이 **세 단어**를 입력한 뒤, 화면의 QR 코드를 휴대폰의 인증 앱(Google OTP 등)으로 찍고 앱에 보이는 6자리 번호로 로그인했어요. 처음 로그인하면 단어의 만료 기한이 해제되고, 그 뒤에는 앱의 번호만으로 로그인해요. 세 단어는 접속이 막혔을 때 필요하니 버리지 않아요. 언제나 둘 다 묻게 하려면 `/admin/settings`의 보안 탭에서 "인증 앱의 번호만으로 로그인"을 꺼요.
- [ ] 로그인한 뒤 `/admin/account`에서 본인이 원할 때 세 단어를 새 세 단어로 직접 바꿀 수 있어요(바꾸면 다른 기기의 세션이 모두 끝나요). 휴대폰을 바꿀 때도 같은 화면에서 새 앱으로 옮겨요. 단어나 휴대폰을 잃어버리면 다른 ADMIN이 `/admin/staff`에서, 또는 서버 콘솔에서 `staff reset`으로 새 세 단어를 발급해 줘야 해요(인증 앱은 다음 로그인 때 다시 등록해요).
- [ ] 콘솔을 `[staff] idle_lock_minutes`(기본 30분) 동안 쓰지 않으면 화면이 잠기고, 인증 앱의 번호로 다시 열리는 것을 확인했어요(`/admin/account`의 "지금 잠그기"로 바로 볼 수 있어요).
- [ ] 수사기관 요청을 다룰 대표 계정을 표시했어요(ADMIN 하나만).
  ```powershell
  .\hz-server.exe staff representative <아이디> --env-file C:\46Hz\hz-server.env
  ```
- [ ] 필요하면 온기 모데레이터(MODERATOR) 계정을 추가로 만들었어요. 스스로 14~17세라고 고른 사람은 일반 답장함을 쓰지 못하고, 그 사람의 편지는 상담 대기열(`/admin/counsel`)로만 가서 운영진(MODERATOR 또는 ADMIN)이 답장해요. `/admin/counsel`에서는 가려진(마스킹된) 편지 내용만 보이고, 쓴 사람의 익명 이름·신뢰도·접속 기록은 보이지 않아요. 세 단어 발급과 로그인은 첫 관리자와 같아요.
  ```powershell
  .\hz-server.exe staff add <아이디> --role moderator --name "<표시 이름>" --env-file C:\46Hz\hz-server.env
  ```
  - 관리자 화면 `/admin/staff`에서도 역할을 온기 모데레이터나 시스템 최고 관리자로 골라 만들 수 있어요. 대시보드에서 활동 중인 운영진 수와 답장을 기다리는 14~17세 편지 수를 확인해요. 나이대는 처음 시작할 때 고른 뒤로는 바꿀 수 없어요.
- [ ] 운영진이 `/admin/account`의 위기 알림 스위치를 켜고 브라우저의 알림 허용 요청을 받아들였어요. 위기(`HIGH`)나 위협(`BLOCKED`)으로 걸린 편지·답장이나 14~17세 편지가 들어오면 알림이 떠요. 알림에는 글 내용이 없고, 누르면 해당 화면이 열려요. 콘솔을 닫아도 와요. "시험 알림 보내기"를 눌러 정말 오는지 확인했어요. 보내지 못했다고 나오면 이 서버에서 브라우저의 알림 서비스로 나가는 TCP 443이 막힌 것이에요(주소는 `docs/operations/staff.md`). 운영체제의 방해 금지·집중 모드가 알림을 가릴 수 있으니 한 번 확인해 둬요.
- [ ] 개발용 계정(`admin`, `moderator`)은 운영 서버가 시작할 때 꺼지고 단어가 지워져요. `.\hz-server.exe staff list --env-file C:\46Hz\hz-server.env`로 확인해요(`words` 칸).

## 8. `HZ_SESSION_SECRET` 교체

바꾸는 것은 값이 새어 나갔거나 그렇다고 의심될 때만이에요. 바꾸면 모든 스태프가 로그아웃되고, **모든 운영진 계정의 세 단어 다이제스트와 등록된 인증 앱도 무효**가 돼요. 새 값을 적용한 뒤에는 모든 운영진 계정에 `staff reset`으로 새 단어를 발급해야 해요.

1. [ ] 새 값을 만들고(`New-Secret 48`) 오프라인 사본을 바꿔요.
2. [ ] `hz-server.env`의 값을 바꾸고 `.\hz-server.exe service restart`.
3. [ ] 활성 운영진 계정마다 새 단어를 발급해 본인에게 직접 건네요.
   ```powershell
   .\hz-server.exe staff reset <아이디> --env-file C:\46Hz\hz-server.env
   ```

앱에서는 "Settings"의 `HZ_SESSION_SECRET` 칸에서 새 값을 만들고(값은 화면에 나오지 않아요, 바꾸기 전에 경고가 떠요), 다시 시작한 뒤 "Staff"에서 활성 계정마다 단어를 다시 발급해요. 오프라인 사본이 필요하면 1번처럼 직접 만든 값을 넣어요.

페퍼(`HZ_MIGRATION_CODE_PEPPER`)는 바꾸지 않아요. 바꾸면 모든 이용자의 편지함 열쇠(`46HZ-XXXX-XXXX`)가 무효가 돼요.

## 9. 백업과 복원 연습

내장 데이터베이스는 WAL 모드라서 `data\46hz.db` 파일(과 `-wal`)을 복사하는 것은 백업이 아니에요. `hz-server backup`이 서버가 도는 중에도 일관된 사본을 뜨고, `Backup-Hz46.ps1`이 그 명령을 부른 뒤 사본을 다시 읽어 확인하고, 개인정보 처리방침이 알리는 보관 기간(`backupRetentionDays`, 기본 30일, `/admin/settings`에서 7~90일)이 지난 사본을 지워요. 스크립트는 그 값을 실행 중인 서버(`http://127.0.0.1:4646/api/v1/config/public`)에서 읽고, 읽지 못하면 경고와 함께 30일을 써요(`-KeepDays`로 따로 정할 수 있어요). 가장 새 사본 7개(`-KeepCount`)는 날짜와 상관없이 남겨요. 시계가 뛰거나 예약 작업이 오래 멈췄을 때 마지막 좋은 사본까지 지우지 않게요. 사본에는 가린 본문, 원문·출처 봉인값, 다이제스트가 모두 들어 있어요. 데이터베이스만큼 비공개로 두고, 정해진 삭제가 백업에서도 끝나도록 그 보관 기간이 지나면 지워요.

- [ ] 한 번 손으로 백업했어요. 데이터베이스와 다른 디스크에 써요.
  ```powershell
  C:\46Hz\Backup-Hz46.ps1 -OutDir D:\46hz-backups
  ```
  사본은 `D:\46hz-backups\46hz-backup-<UTC 시각>.db`와 `<사본>.sha256`이에요. 없던 폴더는 실행한 계정, Administrators, SYSTEM만 열 수 있게 만들어져요. 이미 있던 폴더를 다른 사용자도 읽을 수 있거나 사본이 데이터베이스와 같은 드라이브에 있으면 경고가 나와요. `-WhatIf`를 붙이면 무엇을 쓰고 지울지 보기만 해요.
- [ ] 매일 백업하는 예약 작업을 등록했어요. 2절의 폴더 잠금을 먼저 마쳐요(SYSTEM이 이 폴더의 스크립트를 실행해요).
  ```powershell
  $action = New-ScheduledTaskAction -Execute "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe" -Argument '-NoProfile -NonInteractive -ExecutionPolicy Bypass -File C:\46Hz\Backup-Hz46.ps1 -OutDir D:\46hz-backups' -WorkingDirectory C:\46Hz
  $trigger = New-ScheduledTaskTrigger -Daily -At 03:30
  $principal = New-ScheduledTaskPrincipal -UserId 'NT AUTHORITY\SYSTEM' -LogonType ServiceAccount -RunLevel Highest
  $settings = New-ScheduledTaskSettingsSet -StartWhenAvailable -MultipleInstances IgnoreNew -ExecutionTimeLimit (New-TimeSpan -Hours 2)
  Register-ScheduledTask -TaskPath '\46Hz\' -TaskName 'Database backup' -Action $action -Trigger $trigger -Principal $principal -Settings $settings
  ```
  결과는 `Get-ScheduledTaskInfo -TaskPath '\46Hz\' -TaskName 'Database backup'`의 `LastTaskResult`로 봐요.

  | 종료 코드 | 뜻 |
  | :--- | :--- |
  | 0 | 백업을 쓰고 확인했어요(보관 기간이 지난 사본은 지웠어요) |
  | 1 | 백업이 실패했거나 확인되지 않았어요. 옛 사본은 그대로예요 |
  | 2 | 설정 문제(환경 파일을 못 읽음, PostgreSQL 서버 등). 아무것도 쓰거나 지우지 않았어요 |
  | 3 | 백업은 됐지만 옛 사본 일부를 지우지 못했어요 |
- [ ] 사본을 서버 밖에도 둬요. 일주일에 한 번 가장 새 사본과 `.sha256`을 암호화한 외장 디스크나 다른 PC로 옮기고, 거기서도 `backupRetentionDays`(처리방침이 알리는 기간, 기본 30일)가 지나면 지워요. 처리방침은 백업이 암호화된 저장 장치에만 있다고 알려요.
- [ ] 한 달에 한 번 복원 연습을 해요. 운영 데이터베이스는 건드리지 않고, 비공개로 잠근 연습 폴더에서만 해요.
  ```powershell
  New-Item -ItemType Directory C:\46hz-drill
  icacls C:\46hz-drill /inheritance:r /grant:r "*S-1-5-32-544:(OI)(CI)F" "*S-1-5-18:(OI)(CI)F"
  Copy-Item D:\46hz-backups\46hz-backup-<시각>.db, D:\46hz-backups\46hz-backup-<시각>.db.sha256 C:\46hz-drill\
  cd C:\46hz-drill
  # 1. 해시: 두 줄이 같아야 해요
  (Get-FileHash .\46hz-backup-<시각>.db -Algorithm SHA256).Hash.ToLower()
  (Get-Content .\46hz-backup-<시각>.db.sha256).Split(' ')[0]
  # 2. 사본으로 제공 대장의 해시 사슬과 출처 기록 수를 확인해요
  Set-Content drill.env "HZ_ENV=development`nHZ_DATABASE_PATH=46hz-backup-<시각>.db`nHZ_SETTINGS_PATH=C:\46Hz\settings.toml`nHZ_SETTINGS_OVERRIDE_PATH=override.json"
  C:\46Hz\hz-server.exe verify-register --env-file C:\46hz-drill\drill.env
  C:\46Hz\hz-server.exe origin stats --env-file C:\46hz-drill\drill.env
  # 3. 끝나면 연습 폴더를 지워요(운영 데이터와 같은 내용이에요)
  cd \
  Remove-Item -Recurse -Force C:\46hz-drill
  ```
- [ ] 실제 복원 순서를 알고 있어요(데이터베이스가 망가졌을 때).
  1. `Stop-Service hz-server`
  2. 지금 파일을 옆으로 옮겨요: `data\46hz.db`와, 있으면 `data\46hz.db-wal`, `data\46hz.db-shm`을 `data\damaged-<날짜>\`로. 복원을 확인한 뒤 지워요.
  3. 고른 사본의 해시를 확인하고 `Copy-Item <사본> C:\46Hz\data\46hz.db`. 복사한 파일은 `data` 폴더의 권한을 이어받아 서비스가 열 수 있어요.
  4. `C:\46Hz\hz-server.exe service start`(서비스 계정에 파일 권한을 다시 주고 시작해요), `Invoke-RestMethod http://127.0.0.1:4646/api/v1/health`, 관리자 화면에서 확인해요.
  5. 사본을 뜬 뒤 들어온 편지, 답장, 기록은 잃어요. 사본을 뜬 뒤 보관 기한이 지난 기록은 스케줄러가 다시 지워요. 사본을 뜬 뒤에 비활성화한 운영진 계정과 바꾼 세 단어는 손으로 바로 다시 적용해요. 복원한 일을 운영 기록에 남겨요.
- PostgreSQL 서버는 `hz-server backup`이 거절해요(종료 코드 2). 데이터베이스 소유자로 `pg_dump --format=custom --file 46hz-<날짜>.dump <데이터베이스>`를 쓰고, 복원은 `pg_restore`로 해요. 덤프도 같은 규칙(비공개, `backupRetentionDays`)을 따라요.

### PostgreSQL로 옮기기 (선택, 한 번)

내장 데이터베이스로 운영하던 서버를 PostgreSQL로 바꿀 때예요. `hz-server.env`의 `HZ_DB_ENGINE`만 `postgres`로 바꾸면 서버가 빈 데이터베이스로 시작해요. 그 전에 `hz-server transfer`로 모든 줄을 **비어 있는** PostgreSQL 데이터베이스에 옮겨요. 트랜잭션 하나로 복사하고, 테이블마다 줄 수와 내용, 제공 대장 사슬의 끝이 원본과 같은지 확인한 뒤에만 커밋해요. 어긋나면 전부 되돌리고 대상에는 줄이 남지 않아요. 원본 `data\46hz.db`는 읽기만 해요. 방향은 내장 → PostgreSQL 하나뿐이고, 줄이 있는 데이터베이스에 합치지 않아요.

준비해요.

- [ ] 서버를 이 판으로 올려 한 번 시작했어요(2절 "업그레이드"). 업그레이드와 이전을 한 번에 하지 않아요. 원본의 스키마 버전이 이 `hz-server.exe`가 쓰는 버전이 아니면 거절해요.
- [ ] PostgreSQL이 이 PC 안에서만 들어요. `postgresql.conf`의 `listen_addresses`가 `'localhost'`이고(Windows 설치 프로그램이 `'*'`로 해 두었을 수 있어요. 바꾼 뒤 PostgreSQL 서비스를 다시 시작해요), 방화벽에 5432를 열지 않았어요(3절). `pg_hba.conf`의 `127.0.0.1/32`와 `::1/128` 줄은 `scram-sha-256`이에요.
- [ ] PostgreSQL 서버 로그에 편지 글이나 키 값이 남지 않게 했어요. `postgresql.conf`에서 `log_error_verbosity = terse`(오류가 날 때 `DETAIL` 줄에 충돌한 키 값이나 실패한 행 앞부분이 남지 않아요), `log_statement = 'none'`, `log_min_duration_statement = -1`(느린 쿼리 로그를 켠다면 `log_parameter_max_length = 0`)으로 두고, 오래 남지 않게 `log_truncate_on_rotation = on`과 요일별 `log_filename`(예: `postgresql-%a.log`, 또는 `backupRetentionDays` 안에 삭제)을 정한 뒤 PostgreSQL 서비스를 다시 시작해요.
- [ ] PostgreSQL 데이터 폴더(`C:\Program Files\PostgreSQL\<판>\data`)와 그 안의 로그 폴더(`log\`)를 PostgreSQL 서비스 계정, SYSTEM, Administrators만 읽고 쓸 수 있는지 `icacls`로 확인했어요(`Users`나 `Authenticated Users`가 남아 있으면 빼요).
- [ ] 서버만 쓰는 역할과, 그 역할이 소유하고 인코딩이 `UTF8`인 **빈** 데이터베이스를 만들었어요. 테이블은 `transfer`가 만들어요. 옮기기 전에 서버를 이 데이터베이스로 시작하지 않아요. 서버는 시작하면서 줄(지원 기관 목록, 스케줄러 시계)을 넣어서, 그 뒤에는 비어 있지 않다고 거절해요. 그때는 데이터베이스를 지우고 다시 만들어요.
  ```powershell
  & 'C:\Program Files\PostgreSQL\<판>\bin\psql.exe' -h localhost -U postgres -d postgres
  ```
  ```sql
  CREATE ROLE hz46 LOGIN;
  \password hz46
  CREATE DATABASE hz46_letterbox OWNER hz46 ENCODING 'UTF8' TEMPLATE template0;
  ```
  `\password`는 새 비밀번호를 두 번 묻고, 명령 기록이나 서버 로그에 평문으로 남기지 않아요.
- [ ] 연결 주소를 정했어요: `postgresql://hz46:<비밀번호>@localhost:5432/hz46_letterbox`. 비밀번호는 글자, 숫자, `-` `_` `.` `~`로만 만들면 그대로 쓰고, 다른 문자는 퍼센트 인코딩해요(`@`는 `%40`, `:`는 `%3A`, `/`는 `%2F`, `#`은 `%23`, `?`는 `%3F`, `%`는 `%25`). 다른 PC의 PostgreSQL이면 끝에 `?sslmode=verify-full`을 붙여요(이 연결로 모든 편지가 지나가요). 다른 회사나 다른 나라의 PostgreSQL을 쓰면 데이터를 처리하는 곳과 국가가 바뀌니 옮기기 **전에** 개인정보 처리방침(수탁자·처리 국가)을 먼저 고쳐요(권장 구성은 이 서버 PC에 두는 거예요).
- [ ] `DATABASE_URL`만 환경 파일에 넣었어요. `HZ_DB_ENGINE`은 아직 `embedded`예요. 내장 엔진은 이 값을 쓰지 않아서 도는 서버는 달라지지 않아요. `--env-file`을 붙여 `transfer`를 실행하면 **그 환경 파일에 있는 `DATABASE_URL`만** 써요(셸에 다른 `DATABASE_URL`이 남아 있어도 쓰지 않고, 파일에 없으면 종료 코드 2로 거절해요). 주소를 명령줄에 쓰지 않아요(PowerShell 기록과 프로세스 목록에 남아요). 아래처럼 물어서 받으면 화면과 기록에 남지 않아요.
  ```powershell
  $secure = Read-Host 'DATABASE_URL' -AsSecureString
  $url = [System.Net.NetworkCredential]::new('', $secure).Password
  @{ DATABASE_URL = $url } | ConvertTo-Json -Compress | C:\46Hz\hz-server.exe config set --env-file C:\46Hz\hz-server.env --stdin
  Remove-Variable secure, url
  ```
  Windows PowerShell 5.1의 UTF-8 콘솔이 표준 입력 앞에 붙이는 BOM(U+FEFF)도 `config set --stdin`이 그대로 받아요.
  - 앱에서: "Settings"의 `DATABASE_URL` 쓰기 전용 칸에 넣고 저장해요.

옮겨요.

1. [ ] 지금 백업하고(`C:\46Hz\Backup-Hz46.ps1 -OutDir D:\46hz-backups`, 종료 코드 0), `C:\46Hz\hz-server.exe verify-register --env-file C:\46Hz\hz-server.env`가 출력한 `head:` 줄을 적어 둬요(대장이 비어 있으면 비어 있다고만 나와요).
2. [ ] 미리 봐요: `C:\46Hz\hz-server.exe transfer --dry-run --env-file C:\46Hz\hz-server.env`. 아무것도 쓰지 않고 서비스가 도는 중에도 돼요. 첫 줄이 `dry run: every check passed; nothing was written`이어야 하고, `source:`의 크기(`bytes`)는 `46hz.db`와 `-wal`을 합한 값, `target:`은 주소를 비추지 않고 `DATABASE_URL from the environment file`을 보여 줘요. `FAIL` 줄이 있으면 그 줄에 적힌 대로 고친 뒤 다시 해요.
3. [ ] 서비스를 멈춰요: `C:\46Hz\hz-server.exe service stop`. 서버 관리 앱은 닫아요(앱의 확인이 내장 데이터베이스를 열어 그사이 쓰기가 일어나면 `SOURCE_UNCHANGED`에서 막혀요). 이때부터 다시 시작할 때까지 이용자는 서비스를 쓸 수 없어요.
4. [ ] 옮겨요: `C:\46Hz\hz-server.exe transfer --env-file C:\46Hz\hz-server.env`. 서버가 응답하는 동안에는 거절해요. 첫 줄이 `transferred <줄 수> rows in 32 tables to PostgreSQL: verified and committed`인지, `register:` 줄의 `head: entry <번호> <해시>`가 1단계에서 적은 것과 같은지 봐요(대장이 비어 있었다면 `register: empty (0 entries)`라고 나와요). 종료 코드 1이면 보통 검사 거절이나 커밋 전 오류라 아무것도 커밋하지 않은 것이니, 출력의 `FAIL` 줄이나 오류를 고친 뒤 다시 실행해요(`HZ_DB_ENGINE`은 아직 `embedded`라서, 그동안 `service start`로 내장 데이터베이스를 다시 열어 두어도 돼요). **단**, 표준 오류에 `the commit of the copy failed ... it is not known whether the copy was committed`라고 나오면 `COMMIT` 자체가 오류로 끝나 커밋 여부를 알 수 없는 경우예요: 다시 시도하기 전에 PostgreSQL 데이터베이스를 먼저 확인하고, 줄이 들어 있으면(편지를 포함한 전체 사본이 들어간 상태) 데이터베이스를 지우고 다시 만든 뒤 실행해요.
5. [ ] 엔진만 바꿔요: `'{"HZ_DB_ENGINE": "postgres"}' | C:\46Hz\hz-server.exe config set --env-file C:\46Hz\hz-server.env --stdin`(또는 서버 관리 앱을 다시 열어 "Settings"에서 바꿔요). 이때 `config set`이 이 전환만으로는 내장 데이터베이스가 옮겨지지 않는다는 경고를 내는 것은 정상이에요. **다른 값은 건드리지 않아요.** 페퍼(`HZ_MIGRATION_CODE_PEPPER`), `HZ_SESSION_SECRET`, `HZ_SETTINGS_ENCRYPTION_KEY`, `HZ_PENDING_TEXT_KEY`(로컬 PII 모델 사용 시), 봉인 열쇠가 달라지면 줄을 모두 옮겼어도 편지함 열쇠, 운영진 로그인, 저장된 설정을 쓸 수 없어요.
6. [ ] 시작해요: `C:\46Hz\hz-server.exe service start`.
7. [ ] 확인해요: `Invoke-RestMethod http://127.0.0.1:4646/api/v1/health`의 `dbEngine`이 `postgres`이고 `schemaVersion`이 그대로인지, `verify-register`의 `head:` 줄이 1단계와 같은지(대장이 비어 있으면 비어 있다고 나와요), `origin stats`의 건수가 옮기기 전과 같은지, 관리자 화면에 세 단어로 들어가지는지, 관리 앱 "Overview"의 경고가 비어 있는지.
8. [ ] 문제가 있으면 되돌려요: 서비스를 멈추고 `HZ_DB_ENGINE`을 `embedded`로 되돌린 뒤 시작해요. `data\46hz.db`는 옮기기 전 그대로예요. 바꾼 뒤 PostgreSQL에 쓰인 편지와 기록은 잃고, 그사이 PostgreSQL에서 지운 편지·편지함, 스케줄러가 보관 기한 만료로 지운 기록, 비활성화한 운영진 계정, 바꾼 세 단어, 폐기된 운영진 토큰은 옛 파일에서 다시 살아나요: 운영진 비활성화와 단어 초기화는 손으로 바로 다시 적용하고(기한이 지난 기록은 스케줄러가 다시 지워요), 되돌린 사실을 운영 기록에 남기며 되돌리기 창은 짧게 유지해요.

옮긴 뒤에 해요.

- [ ] 매일 백업을 `pg_dump`로 바꿨어요. `Backup-Hz46.ps1`은 PostgreSQL 서버에서 종료 코드 2로 끝나고 아무것도 쓰지 않아서, 그대로 두면 이날부터 새 백업이 없어요. 옛 작업을 지우고 `pg_dump`를 부르는 작업을 같은 방식(SYSTEM, 매일)으로 등록해요. 비밀번호는 명령줄이 아니라 Administrators와 SYSTEM만 읽는 pgpass 파일로 줘요(한 줄 `localhost:5432:hz46_letterbox:hz46:<비밀번호>`, 비밀번호 안의 `:`와 `\`는 앞에 `\`를 붙여요). 덤프는 데이터베이스와 다른 디스크의 잠근 폴더에 쓰고, 옛 사본처럼 `backupRetentionDays`가 지나면 지워요(이 삭제도 작업에 넣어요).
  ```powershell
  Unregister-ScheduledTask -TaskPath '\46Hz\' -TaskName 'Database backup'
  # 새 작업이 실행할 내용(예)
  $env:PGPASSFILE = '<잠근 폴더>\pgpass.conf'
  & 'C:\Program Files\PostgreSQL\<판>\bin\pg_dump.exe' -h localhost -U hz46 -d hz46_letterbox --format=custom --file "D:\46hz-backups\46hz-$(Get-Date -Format yyyyMMdd-HHmm).dump"
  ```
- [ ] 복원 연습을 PostgreSQL로 다시 했어요. 빈 연습 데이터베이스에 `pg_restore`로 덤프를 복원하고, 그 데이터베이스를 가리키는 연습용 환경 파일로 `verify-register`와 `origin stats`를 확인한 뒤 연습 데이터베이스를 지워요. 12절의 매주·매달 점검은 새 작업과 덤프에 그대로 적용해요.
- [ ] 서버 PC를 처음 다시 시작한 뒤 서비스를 확인했어요. `hz-server` 서비스는 PostgreSQL 서비스에 의존하지 않아요. 부팅할 때 PostgreSQL보다 먼저 뜨면 시작에 실패하고 10초, 30초, 60초 뒤에 다시 시도해요. 재부팅한 뒤 `C:\46Hz\hz-server.exe service status`와 `/api/v1/health`를 봐요.
- [ ] 옛 내장 파일을 지웠어요. `data\46hz.db`, `data\46hz.db-wal`, `data\46hz.db-shm`과 옛 `46hz-backup-*.db`, `.db.sha256`(서버 밖에 둔 사본 포함)에는 가린 본문과 원문·출처 봉인값이 그대로 들어 있어요. 새 데이터베이스를 믿게 될 때까지만 되돌아갈 길로 두고, `backupRetentionDays`(기본 30일) 안에 지워요.

## 10. ASN 표 (`/diagnosis` 전용, 선택)

ASN 표는 `/diagnosis`("내 연결 진단")에서 방문자에게 자기 연결의 통신망 번호와 이름을 보여 줄 때만 써요. 출처 기록에는 통신망을 저장하지 않고, 운영진 화면과 "내 기록"에도 나오지 않아요. 표 없이 운영해도 돼요.

- [ ] (쓴다면) 매달 ASN 표를 받는 예약 작업을 등록했어요. SYSTEM으로 돌고, 표 경로는 `hz-server.env`의 `HZ_ASN_DATA_PATH`를 따라요.
  ```powershell
  C:\46Hz\Register-AsnUpdateTask.ps1 -WhatIf   # 무엇을 등록할지 보기만 해요
  C:\46Hz\Register-AsnUpdateTask.ps1 -RunNow   # 등록하고 바로 한 번 받아요
  Get-ScheduledTaskInfo -TaskPath '\46Hz\' -TaskName 'ASN table update'   # LastTaskResult 0이면 성공
  ```
  표가 없거나 받기에 실패해도 편지·답장·구절 댓글은 막히지 않고, `/diagnosis`의 통신망이 "알 수 없음"으로 나와요. 표가 들어갔는지는 바깥(휴대전화 데이터 등)에서 `https://<도메인>/diagnosis`를 열어 통신망 줄로 확인해요. 관리자 대시보드에는 표 날짜가 더 이상 없어요. 작업을 지울 때는 `-Unregister`를 써요.
- [ ] 스키마 15로 올린 판(통신망을 저장하지 않는 첫 판)으로 업그레이드한 뒤, 예전에 저장된 통신망 값이 남지 않게 했어요. 첫 시작의 마이그레이션이 `origin_records`의 `asn`, `asn_name` 값을 먼저 비운 다음 두 열을 지워요.
  - 내장 SQLite는 지운 내용을 0으로 덮어써요(`secure_delete`). 따로 할 일이 없어요.
  - PostgreSQL은 열을 지워도 옛 값이 디스크에 남아 있어요. 업그레이드가 끝나면 데이터베이스 소유자(서버가 쓰는 계정)로 한 번 정리해요. 실행하는 동안 그 테이블이 잠기니 이용이 적은 때에 해요.
    ```powershell
    psql -h <host> -U <owner> -d <db> -c "VACUUM FULL origin_records;"
    ```
    비밀번호는 명령줄에 쓰지 말고 psql이 물을 때 입력해요. 비밀번호가 든 `DATABASE_URL`을 명령줄에 붙이면 PowerShell 기록(PSReadLine)과 프로세스 목록에 그대로 남아요.
  - 업그레이드 전에 뜬 백업에는 옛 값이 남아 있어요. 다른 사본처럼 비공개로 두고, `backupRetentionDays`가 지나면 지워져요(9절).

## 11. 유출 대응

법 해석은 변호사 확인 전이에요. 실제 사고 때는 대표가 변호사와 함께 판단해요.

1. [ ] 알게 된 시각을 적어요. 72시간은 이때부터 세요.
2. [ ] 새는 길을 막아요(필요하면 `Stop-Service hz-server`나 방화벽 차단). 노출됐을 수 있는 비밀을 바꿔요.
   - `HZ_SESSION_SECRET`: 8절 순서대로.
   - 서버 서명 열쇠: 새 파일로 만들고(`.\hz-server.exe seal-signing-key keys\seal-signer-<날짜>.asc`), `HZ_SEAL_SIGNING_KEY`를 바꾼 뒤 `.\hz-server.exe service restart`로 다시 시작하고, 새 공개 쪽을 대표에게 줘요. 이 명령이 서비스 계정에 새 열쇠를 읽을 권한을 줘요(`Restart-Service`는 주지 않아서, 운영 서버가 새 열쇠를 못 읽고 시작하지 못해요). 새 공개 쪽(`keys\seal-signer-<날짜>.public.asc`)은 대표의 열쇠 PC로도 옮기고 그 지문을 `seal status`와 맞춰요(그 뒤에 내보낸 묶음의 서명을 확인하는 데 써요). 새어 나간 서명 열쇠로는 봉인을 열 수 없지만 가짜 서명을 만들 수 있어요.
   - 대표의 여는 열쇠: 노출되었거나 의심되면 키트 안내(`GUIDE-ko.txt`) 5절대로 새 열쇠를 만들어 `HZ_SEAL_PUBLIC_KEYS`를 먼저 바꾸고, 그다음에야 옛 열쇠의 폐기 인증서를 써요. 폐기 인증서를 `HZ_SEAL_PUBLIC_KEYS` 파일에 넣지 않아요(폐기된 열쇠는 서버가 거부해 시작하지 않아요).
   - AI 공급자 키, Cloudflare 토큰, 그 밖에 `hz-server.env`의 비밀 값.
   - 페퍼는 바꾸면 모든 편지함 열쇠가 무효가 되니 대표가 판단해요.
3. [ ] 증거를 남겨요. 서버 로그(`C:\46Hz\logs`), Windows 이벤트 로그, Caddy 실행 로그, `/admin/access-log`의 스태프 접속 기록을 관리자만 여는 곳에 복사해요. 지우거나 덮어쓰기 전에 해요.
4. [ ] 무엇이 나갔는지 정리해요. 데이터베이스나 백업이 나갔다면 개인정보를 가린 편지·답장 본문, 운영진이 보는 평문(시각, 앱 종류, OS 계열, 봉인 상태), 다이제스트가 포함돼요. 통신망(ASN)은 스키마 15부터 저장하지 않아요. 그 전에 뜬 백업이 나갔다면 그 백업에는 통신망 번호와 이름도, 스키마 18 전 백업에는 미봉인 원문도 들어 있을 수 있어요. 원문·출처 봉인값은 대표의 여는 열쇠 없이는 열리지 않아요. 여는 열쇠가 서버에 없었다는 점도 기록해요.
5. [ ] 72시간 안에 알리고 신고해요. 개인정보 보호법 제34조와 시행령에 따라 알게 된 때부터 72시간 안에 정보주체에게 알리고, 신고 요건(예: 1천 명 이상, 민감정보, 외부의 불법 접근)에 해당하면 개인정보보호위원회나 한국인터넷진흥원(KISA)에 신고해요. 알릴 내용은 유출된 항목, 시점과 경위, 피해를 줄이는 방법, 우리가 한 조치와 피해 구제 절차, 피해 신고를 받는 연락처예요.
6. [ ] 연락처를 모르는 이용자(익명 서비스라 거의 모두)를 위해 홈페이지에 30일 이상 게시해요. 아직 사이트 공지 설정은 없으니, 게시 방법(예: Caddy로 공지 페이지 띄우기)을 미리 정해 두세요.
7. [ ] 끝나면 경위, 조치, 재발 방지 대책을 기록해요.

## 12. 정기 점검

| 주기 | 할 일 |
| :--- | :--- |
| 매일 | 백업 예약 작업(자동), 서버 관리 앱 "Overview"의 경고(운영 검사, 봉인 실패·주소 없음·가림 대기 건수, 시계, 디스크, 로그인할 수 있는 ACTIVE ADMIN 없음) |
| 매주 | 백업 작업 결과(`LastTaskResult` 0), 가장 새 사본을 서버 밖으로, "Configuration history"에서 모르는 설정 변경이 없는지 |
| 매달 | Windows 업데이트와 재시작, Caddy 판 확인(업그레이드 뒤에는 `https://<도메인>/diagnosis`에서 HTTP·TLS·키 교환·ECH·도착 주소 확인), HTTP/3를 켰다면 주소 감시 작업과 검사 작업의 결과(`LastTaskResult`)와 `C:\Caddy\bind-watch.log`, ASN 작업 결과(쓴다면), 복원 연습, `verify-register`, `origin stats`(봉인 실패, 열쇠 만료일), 스태프 접속 기록 점검 표시(`/admin/access-log`) |
| 반기 | `.\hz-server.exe compliance report --half <연도>-H1` 또는 `H2`, 그때 `verify-register`가 출력한 대장 사슬의 끝(줄 번호와 해시)을 집계와 함께 서버 밖 오프라인에 보관(대장의 유일한 바깥 기준점), 열쇠 PC 앱의 "연습"으로 두 USB 사본의 복원 확인(대표) |
| 사람이 바뀔 때 | 그만둔 스태프는 `staff disable <아이디>`, 열쇠와 오프라인 사본을 누가 가졌는지 다시 확인 |
