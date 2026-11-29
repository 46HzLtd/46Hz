# 출처 봉인과 열쇠 PC

법이 요구하는 접속 기록을 서버도 운영진도 읽을 수 없게 봉인하는 방법과, 대표의 오프라인 열쇠 PC에서 쓰는 앱과 키트를 적었어요.

[문서 안내로 돌아가기](../../README.md#문서)

## 출처 봉인 열쇠 (`hz-seal` / `hz-unseal`)

편지를 확정하거나 답장, 구절 코멘트를 제출할 때마다 출처 기록 하나를 같은 트랜잭션에 남겨요. 그때 모은 접속 정보는 서버의 순수 양자 내성 도장 열쇠(FIPS 204 `ML-DSA-87`)로 서명한 뒤 대표의 순수 양자 내성 공개 열쇠(FIPS 203 `ML-KEM-1024` + FIPS 205 `SLH-DSA-SHAKE-256s`)로 봉인해요.

서버에는 대표의 비밀 열쇠를 절대 두지 않으며, 서버는 봉인을 열 수 없어요. 여는 일은 대표의 오프라인 열쇠 PC에서 `hz-unseal`(열쇠 PC 앱 `Hz46.Unseal`)로만 해요(아래 "열쇠 PC 앱과 키트").

- **순수 양자 내성 v4 열쇠만 받아요 (고전 비대칭 암호 0%)**
  - 대표 공개 열쇠는 `46hz-seal-pubkey-v4` 형식 하나뿐이에요.
  - 해시 기반 `SLH-DSA-SHAKE-256s` 루트 키가 `ML-KEM-1024` 암호화 키의 결합과 폐기를 서명하고, 열쇠 PC에서 `hz-unseal generate`가 만들어요.
  - 고전·혼합 OpenPGP 열쇠가 하나라도 섞이면 서버가 시작하지 않고 `config check`도 거부해요.
  - 봉인 봉투(`46hz-seal-v4`)는 `ML-KEM-1024` + `HKDF-SHA-512` + `AES-256-GCM`(전체 헤더 AAD)이고 그 안에 서버의 `ML-DSA-87` 서명이 들어 있어요.
  - `ml-kem =0.3.4`, `ml-dsa =0.1.2`, `slh-dsa =0.2.0-rc.5`에 고정하며, OpenPGP(`pgp`)와 GnuPG는 완전히 제거했어요.
- **봉인 안에만 있는 것** (형식 `46hz-origin-v4`): 접속 주소와 출발 포트, User-Agent, 클라이언트가 알린 기기 모델과 OS, 요청이 도착한 서버 주소와 포트. 평문 테이블이나 로그, API 응답에는 남기지 않아요.
  - **좁은 자기 반향 예외 (`/diagnosis`, 2026-11-21 결정)**
    - 이용자가 직접 `/diagnosis`("내 연결 진단")를 열었을 때(`GET /api/v1/diagnosis`)만 이번 요청이 실어 보낸 연결 정보(IP·출발 포트·주소 패밀리·오프라인 ASN·도착 서버 주소/포트·HTTP 프로토콜·TLS 버전/암호/키 교환 방식/ECH·User-Agent·기기 정보·봉인 열쇠 준비 상태·로그인 시 편지함 요약)를 요청자 본인 화면에만 그대로 되돌려 보여 줘요(`Cache-Control: no-store`).
    - 저장·봉인·로그 기록·직원 열람은 하지 않고, 이미 저장된 봉인 기록을 여는 기능도 여전히 없어요.
- **운영진이 보는 것**
  - 수집 시각, 클라이언트 종류(`web` · `maui` · `winui` · `other`), OS 계열(`android` · `ios` · `windows` · `macos` · `linux` · `chromeos` · `other`, 클라이언트가 스스로 알린 값이고 모르면 비어 있어요), 봉인 상태뿐이에요.
  - 통신망(ASN)은 저장하지도 보여 주지도 않아요.
- **오프라인 ASN 표 (`/diagnosis` 전용, 선택)**
  - `HZ_ASN_DATA_PATH`의 표는 `/diagnosis`에서 방문자에게 지금 연결의 통신망 번호·이름을 보여 줄 때만 찾아봐요.
  - 출처 기록에는 저장하지 않으며, 스키마 15 마이그레이션이 예전에 저장된 `origin_records.asn`·`asn_name` 값을 비운 뒤 두 열을 지웠어요(PostgreSQL은 업그레이드 뒤 `VACUUM FULL origin_records`, [`CHECKLIST.md`](../../deploy/windows/CHECKLIST.md) 10절).
  - [`scripts/windows/Update-AsnData.ps1`](../../scripts/windows/Update-AsnData.ps1)로 `iptoasn.com`의 5열 TSV를 내려받아 줄 수·형식을 검증한 뒤 이름 바꾸기로 원자적 교체해요(데이터 파일은 저장소나 릴리스 zip에 넣지 않아요).
  - 파일이 바뀌면 서버가 다시 읽고, 표의 국가 코드는 버려요.
  - 표가 없으면 `/diagnosis`의 통신망이 "알 수 없음"으로 나오고, 편지·답장·코멘트 접수는 정상 동작해요.
- **도착 주소와 포트·연결 진단 헤더**
  - 프록시 없이 직접 받는 서버는 연결을 받은 소켓의 주소를 써요.
  - 프록시 뒤에서는 `hz-server`가 프록시의 루프백 연결만 보기 때문에, 프록시가 덮어쓴 헤더를 `HZ_SERVER_IP_HEADER`, `HZ_SERVER_PORT_HEADER`로 지정해야 기록돼요([`deploy/windows/Caddyfile.example`](../../deploy/windows/Caddyfile.example), Caddy 2.8.0 이상).
  - `/diagnosis` 표시 전용의 HTTP 프로토콜·TLS 버전·암호·ECH·키 교환 방식 헤더(`HZ_HTTP_PROTO_HEADER`, `HZ_TLS_VERSION_HEADER`, `HZ_TLS_CIPHER_HEADER`, `HZ_TLS_ECH_HEADER`, `HZ_TLS_GROUP_HEADER`, ECH 헤더는 Caddy 2.10.0 이상, 키 교환 방식은 아래의 46Hz용 Caddy 빌드)까지 포함해 `Caddyfile.example`에 `header_up` 여덟 줄이 있고, 지정하지 않으면 추측하지 않고 비워 둬요.
- **봉인 재설정 (스키마 17, 마이그레이션 0017)**
  - 이용자가 없던 때에 봉인을 한 번에 순수 양자 내성 v4 구조로 바꿨어요.
  - 이제 쓰고 읽는 형식은 `46hz-origin-v4`, `46hz-copy-v3`, `46hz-text-v3`뿐이고, 예전 형식(`46hz-origin-v1`~`v3`, `46hz-copy-v1`~`v2`, `46hz-text-v1`~`v2`)과 고전·OpenPGP 열쇠로 봉인한 값은 어디서도 열지 않아요.
  - 마이그레이션은 보존 요청이 걸리지 않은 재설정 전 봉인(`SEALED` 출처 기록과 봉인 사본)을 모두 지우고, 대장에서 월간 목록 보관(`MANIFEST`)과 디스크 파쇄(`DISC_SHREDDED`) 두 종류를 없애요(그런 줄이 있으면 마이그레이션이 되돌려져요).
  - UDP 출처 확인(`udpProbe`)과 달마다 굽는 디스크도 함께 없어졌어요.
  - 올리기 전에는 `hz-server migrate --dry-run [--env-file <경로>]`이 데이터베이스를 읽기만 하며 지울 봉인 수, 보존 요청으로 남을 수, 막는 대장 줄을 보여 줘요.
- **보관 등급과 연장(P7)**
  - 평범한 출처 기록(`ORDINARY`)은 `originRetentionMonths`(기본 3개월, 3~12개월)가 지나면 스케줄러가 지워요.
  - 위기(`HIGH` · `BLOCKED`)로 판정된 편지 확정과 답장 제출, 위험도 상향, 편지·답장 거절, 답장 신고, 계정 정지 등으로 문제가 된 기록은 `TROUBLING` 등급으로 승격되어 `troublingRetentionMonths`(기본 12개월, 12~36개월) 동안 보관한 뒤 정리해요(한 번 올라간 등급은 내려가지 않으며, AI 장애 시 자동 보류되는 `SENSITIVE`만으로는 승격하지 않아요).
  - 스태프는 `/admin/compliance`에서 출처 등급, 예정 보관 기한, 문제 기록 목록을 볼 수 있어요.
- **삭제한 문제 편지의 봉인 사본(P8)**
  - `TROUBLING`으로 올라간 편지(신고된 답장이 달린 편지 포함)를 작성자가 삭제하면, 원문·가공 본문·신고 사유를 서버 `ML-DSA-87` 서명 열쇠와 대표 순수 양자 내성 공개 열쇠로 봉인(`46hz-copy-v3`, 평문 미보관)해 `sealed_items`에 `troublingRetentionMonths` 동안 남긴 뒤 편지를 지워요.
  - 작성자에게만 삭제 전 화면에서 보관 여부·보관 기한과 이의 제기 연락처(`retentionAppealContact`, 기본 비어 있으며 비어 있으면 개인정보 처리방침의 안내를 따름)를 보여 주고, 다른 답장 작성자에게는 노출하지 않아요.
  - 사본은 열쇠 PC에서 `hz-unseal open --expect copy:<id>`로 열어 서명과 바인딩을 확인하고, 봉인 열쇠가 없는 개발 서버에서는 경고만 남긴 채 안전하게 삭제해요.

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

봉인을 쓰는 쪽의 형식과 열쇠 규칙은 [`crates/hz-seal/README.md`](../../crates/hz-seal/README.md), 여는 쪽의 명령과 암호문구, OpenSSL 3.5+ 비상 경로는 [`crates/hz-unseal/README.md`](../../crates/hz-unseal/README.md)에 정리되어 있어요.

## 열쇠 PC 앱과 키트 (`Hz46.Unseal` · `hz-unseal`)

봉인을 여는 일은 인터넷과 떨어진 대표의 열쇠 PC에서만 해요. 그 PC에는 서버 프로그램 없이 열쇠 PC 키트만 둬요.

```powershell
# 커밋한 트리로 만들어요 (열쇠 PC가 arm64면 --arch arm64).
# gnullvm 타깃으로 빌드하므로 llvm-mingw가 PATH에 있어야 해요(Windows on Arm에서는 개발 셸이 올려 줘요). 최초 1회 rustup target add x86_64-pc-windows-gnullvm
npm run package:keypc -- --arch x64
```

- **키트**
  - `dist/46hz-keypc-<버전>-<커밋>-<아키텍처>.zip`과 그 `.sha256`이에요.
  - zip 하나에 `hz-unseal.exe`, 자체 포함으로 게시한 앱 폴더 `Hz46.Unseal\`(.NET과 Windows App SDK 런타임 포함)과 그것을 여는 `Hz46.Unseal.cmd`, 한국어 안내 [`GUIDE-ko.txt`](../../deploy/keypc/GUIDE-ko.txt), `LICENSE`, `THIRD_PARTY_NOTICES.md`, `SHA256SUMS`가 들어 있고, `hz-server` · `hz-indexer`는 들어 있지 않아요.
  - 변경이 있는 트리는 거절하고(`--allow-dirty`면 이름이 `<커밋>-dirty`), 끝에 `hz-unseal selftest`로 시험해요.
  - 릴리스 첨부 파일이 아니에요.
  - zip의 SHA-256 값은 zip과 따로 열쇠 PC로 가져가 맞춰 봐요.
- **앱이 하는 일**
  - 시작할 때 `hz-unseal selftest`.
  - **열쇠 만들기**: USB A의 빈 폴더, 사용자 ID, 암호문구 두 번 → `secret.asc`, OpenSSL 비상 복원 사본 `secret-openssl.pem`, `public.asc`, `revocation.asc`, `fingerprint.txt` 다섯 파일과 자체 확인 → 지문 카드 → USB B로 백업과 그 사본의 복원 연습
  - **연습**: 아무 사본으로 견본을 봉인하고 열어 보고 비상 복원 사본까지 확인해요(아무것도 쓰지 않아요).
  - **묶음 열기**: `bundle-info`로 항목마다 이 열쇠로 봉인되었는지 미리 보고, 암호문구 한 번으로 `open --bundle`
  - 열쇠 PC 밖으로 나가는 것은 `public.asc`와 `fingerprint.txt`뿐이에요.
- **암호문구**
  - 앱의 암호 칸에 입력하고, 앱은 그것을 `hz-unseal`에 표준 입력으로만 넘겨요.
  - 명령줄 인자, 파일, 환경 변수, 로그에는 절대 들어가지 않고 앱도 저장하지 않아요.
  - 16자 이상, 제어 문자 없음, 앞뒤 공백 없음이에요.
  - 비밀 열쇠는 고정 Argon2id(v19, 64 MiB, t=3, p=1) + AES-256-GCM(헤더 AAD)으로 보호되고 만료가 없어요.
- **OpenSSL 3.5+ 비상 경로**
  - `hz-unseal`을 쓸 수 없는 비상 상황에는 표준 암호화 PKCS#8 PEM 사본 `secret-openssl.pem`을 OpenSSL 3.5 이상(`openssl pkeyutl -decap` · `-verify`)으로 독립 복호화·검증할 수 있어요.
  - 절차는 키트 안내 6절과 [`crates/hz-unseal/README.md`](../../crates/hz-unseal/README.md)에 있어요.
- **경계**
  - `hz-unseal`은 비밀 열쇠를 받거나 풀거나 만들고 봉인을 복호화하는 46Hz의 유일한 프로그램이에요.
  - 바이너리 전용 크레이트라 어떤 크레이트도 의존할 수 없고, [`scripts/workspace_boundaries.test.ts`](../../scripts/workspace_boundaries.test.ts)와 [`scripts/package_windows.test.ts`](../../scripts/package_windows.test.ts)가 서버 쪽 빌드(크레이트 의존성, 이미지, Linux tarball, Windows 서버 zip)에 들어가지 않는지 지켜요.
