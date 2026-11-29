# 운영진 계정과 패스키

첫 관리자를 만들고 패스키를 등록하는 방법, 운영진의 역할과 계정 관리 명령을 적었어요.

[문서 안내로 돌아가기](../../README.md#문서)

## 첫 관리자 만들기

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

## 패스키 등록

- 단어를 받은 사람은 자기 기기에서 `https://<도메인>/admin`을 열고 패스키 만들기를 골라 단어를 입력해요.
- 서버 PC의 `http://127.0.0.1:4646/admin`에서는 패스키를 만들 수 없어요(IP 주소는 신뢰 당사자가 될 수 없어요).
- 패스키가 등록되면 단어는 바로 지워지고, 그 뒤로는 아이디 없이 **패스키 하나로만** 로그인해요(지문, 얼굴, PIN 같은 사용자 확인 필수, 동기화 패스키 허용, ES256 · EdDSA · RS256).
- 단어는 실시간 설정 `[staff] enrollment_days`(기본 7일, 1~30일) 안에만 쓸 수 있어요.

- **패스키 더 추가하기**: 로그인한 상태에서 `/admin/account`에서 추가해요. 같은 의식 안에서 기존 패스키로 한 번 더 확인해야 하고, 추가해도 세션은 끊기지 않아요. 예비 기기에 두 번째 패스키를 등록해 두기를 권해요(계정당 최대 `[staff] passkeys_max`, 기본 10개).
- **이름 바꾸기와 지우기**: 본인은 자기 패스키 이름을 바꾸거나 지울 수 있지만 마지막 하나는 지울 수 없어요. 지우면 그 계정의 다른 세션이 모두 끝나요.
- **잃어버렸을 때**: 다른 관리자가 `/admin/staff`에서 패스키 하나를 지우거나 계정을 초기화해요. 초기화하면 모든 패스키가 지워지고 새 등록 단어가 나오며, 그 계정의 세션이 모두 끝나요. 서버 콘솔에서는 `hz-server staff reset <아이디>`로 같은 일을 해요.
- **저장하는 것**: 패스키는 공개 열쇠, 자격 증명 ID, 서명 카운터, 별칭, 만든 때와 마지막 사용 때만 저장해요(기기 모델이나 transports는 저장하지 않아요). 생체 정보는 기기 밖으로 나가지 않아요. 등록 단어는 `HZ_SESSION_SECRET`으로 키를 건 PBKDF2 다이제스트로만 남아요.

## 계정 관리와 역할

- 로그인 수단은 패스키뿐이에요. 비밀번호, 인증 앱(OTP), 계정 잠금은 없어요.
- 틀린 단어는 어느 계정에도 세지 않고 접속 주소마다 `[security.admin_login]` 한도로만 막아요(패스키 로그인, 등록 옵션과 완료, 패스키 추가를 세고, 로그인과 패스키 추가의 옵션 요청만 세지 않아요).
- MCP와 스크립트용 운영진 권한은 지금처럼 `HZ_MCP_TOKEN`이에요.
- 추가 계정 관리는 `/admin/staff`에서, 콘솔 관리는 `hz-server staff list | disable <아이디> | enable <아이디> | reset <아이디> | representative <아이디> [--clear]`를 사용하세요(`representative`는 [수사기관 요청과 제공 대장](compliance.md)).

- **역할**
  - `staff add`의 `--role admin | moderator | counselor`(웹 콘솔 `/admin/staff`의 역할 선택도 같아요).
  - ADMIN은 모든 화면, MODERATOR는 편지·답장 검토와 신고·검토 기록·컴플라이언스·대시보드, COUNSELOR는 상담가 화면(`/admin/counsel`)과 내 계정만 열 수 있어요.
  - 상담가가 다른 관리 경로를 부르면 `403 FORBIDDEN`이고 MCP도 거절돼요(`-32003`).
  - ADMIN이 아닌 역할로 바꾸면 대표 표시는 함께 떨어져요.

```bash
hz-server staff add <아이디> --role counselor --name "<표시 이름>"
```

네이티브 앱(Android, Windows)에는 운영진 로그인이 없고, 설정 화면에서 브라우저로 `{서버 주소}/admin`을 열어요.
