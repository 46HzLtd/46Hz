# 운영진 계정과 세 단어 로그인

첫 관리자를 만들고 세 단어로 로그인하는 방법, 운영진의 역할과 계정 관리 명령을 적었어요.

[문서 안내로 돌아가기](../../README.md#문서)

## 첫 관리자 만들기

운영 서버는 계정 없이 시작하므로 서버 콘솔에서 첫 관리자를 만들어야 해요. 명령은 **세 개의 영어 로그인 단어**를 한 번만 출력해요.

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

## 세 단어 로그인과 교체

- 단어를 받은 사람은 `https://<도메인>/admin`을 열고 아이디 없이 **세 단어만** 입력해 로그인해요.
- 새로 발급한 세 단어는 실시간 설정 `[staff] enrollment_days`(기본 7일, 1~30일) 안에 한 번 로그인해야 활성화돼요. 처음 로그인에 성공하면 만료 기한이 해제되고, 그 뒤로는 바꾸거나 초기화할 때까지 같은 세 단어로 계속 로그인해요.
- **본인이 직접 바꾸기**: 로그인한 상태에서 `/admin/account`에서 현재 세 단어를 확인한 뒤 새 세 단어로 교체할 수 있어요. 새 세 단어는 이때 한 번만 표시되고 바로 활성화되며, 이 계정의 다른 기기 세션이 모두 끝나고 현재 세션만 새 토큰으로 이어져요(세션 만료 시각은 연장되지 않아요).
- **잊어버렸을 때**: 다른 관리자가 `/admin/staff`에서 계정을 초기화하거나, 서버 콘솔에서 `hz-server staff reset <아이디>`를 실행해요. 초기화하면 새 세 단어가 발급되고 그 계정의 모든 세션이 끝나요.
- **저장하는 것**: 세 단어는 원문으로 저장하지 않고 `HZ_SESSION_SECRET`으로 키를 건 PBKDF2-HMAC-SHA256 다이제스트로만 남아요. `HZ_SESSION_SECRET`을 바꾸면 모든 운영진이 로그아웃되고 저장된 모든 세 단어 다이제스트도 무효가 되어 계정마다 `staff reset`이 필요해요.

## 계정 관리와 역할

- 로그인 수단은 세 단어뿐이에요. 아이디 입력, 비밀번호, 패스키, 인증 앱(OTP), 계정 잠금은 없어요.
- 틀린 단어는 어느 계정에도 세지 않고 접속 주소마다 `[security.admin_login]` 한도로만 막아요.
- MCP와 스크립트용 운영진 권한은 지금처럼 `HZ_MCP_TOKEN`이에요.
- 추가 계정 관리는 `/admin/staff`에서, 콘솔 관리는 `hz-server staff list | disable <아이디> | enable <아이디> | reset <아이디> | representative <아이디> [--clear]`를 사용하세요(`representative`는 [수사기관 요청과 제공 대장](compliance.md)).

- **역할**
  - `staff add`의 `--role admin | moderator`(웹 콘솔 `/admin/staff`의 역할 선택도 같아요).
  - ADMIN은 모든 화면, MODERATOR는 편지·답장 검토, 14~17세 상담 화면(`/admin/counsel`), 신고·검토 기록·컴플라이언스·대시보드와 내 계정을 열 수 있어요.
  - MODERATOR가 사용자·운영진·설정·접근 기록·지원 정보 관리 경로를 부르면 `403 FORBIDDEN`이고 MCP도 거절돼요(`-32003`).
  - ADMIN이 아닌 역할로 바꾸면 대표 표시는 함께 떨어져요.

```bash
hz-server staff add <아이디> --role moderator --name "<표시 이름>"
```

네이티브 앱(Android, Windows)에는 운영진 로그인이 없고, 설정 화면에서 브라우저로 `{서버 주소}/admin`을 열어요.

## 기간별 운영 실적

관리자와 모더레이터는 `/admin` 아래에서 기관 운영 실적 요약을 펼쳐 조회하고 CSV로 내려받거나 인쇄해요.

- `GET /api/v1/admin/operations-report`는 `tz` 시간대의 시작일(`from`)과 종료일(`to`)을 포함해 최대 366일을 집계해요. 웹은 브라우저 시간대를 써요. 날짜를 비우면 이번 달 1일부터 오늘까지예요.
- 편지와 답장은 작성일, 검토 이력과 새 편지함은 각각 기록일과 생성일로 세요. 초안은 제외해요. 승인·전달 여부와 남아 있는 데이터는 조회 시점 기준이라 나중에 같은 기간을 조회하면 달라질 수 있어요.
- 활동 참여자는 편지를 확정하거나 답장을 제출한 일반 편지함을 중복 없이 세요. 0은 그대로, 1~4는 비공개로 표시해요. 다른 건수는 숨기지 않으니 작은 집단의 결과를 공유할 때 주의하세요.
- 본문·감정·주제·개인별 내역은 포함하지 않아요. 검토 이력에는 자동으로 남는 제출 기록도 들어가요.
