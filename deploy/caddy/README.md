# 46Hz용 Caddy 빌드

이 폴더의 스크립트는 `hz-server` 앞에 두는 Caddy를 만들어요. Caddy v2.11.9에 두 모듈을 더해요. 유한회사 사십육헤르쯔가 운영하는 서버(Zetin)도 이 빌드를 써요(`C:\Caddy\caddy.exe`).

| 모듈 | 하는 일 |
| :--- | :--- |
| `dns.providers.cloudflare` (`github.com/caddy-dns/cloudflare` v0.2.4) | ECH 열쇠를 Cloudflare DNS의 HTTPS 레코드로 내요(`Caddyfile.example`의 ECH 설명). |
| `http.handlers.hz_tls_info` (이 폴더의 `hztls`) | 방문자의 TLS 연결이 쓴 키 교환 방식(예: 양자 내성 하이브리드 `X25519MLKEM768`)을 자리표시자 `{hz.tls.group}`에 넣어요. |

공식 caddy.exe로도 운영할 수 있어요. 그때는 Caddyfile에서 `hz_tls_info` 줄을 빼고(`/diagnosis`에 키 교환 방식이 나오지 않아요), ECH를 쓴다면 DNS 공급자 모듈을 따로 넣어요(`deploy/windows/Caddyfile.example`의 설명). 이 빌드에 맞춘 Caddyfile(`dns` 줄, `hz_tls_info` 줄)을 그대로 두고 공식 caddy.exe로 바꾸면 Caddy가 시작하지 못해요. 그래서 Caddy를 올릴 때도 이 스크립트로 만든 파일을 써요(`deploy/windows/CHECKLIST.md` 4절).

## 왜 모듈이 있나요

`/diagnosis`는 방문자에게 자기 연결의 TLS 버전, 암호화 스위트, ECH와 함께 키 교환 방식을 보여 줘요(대표 결정, 2026-11-22). Caddy가 넘길 수 있는 TLS 자리표시자는 `version`, `cipher_suite`, `resumed`, `proto`, `server_name`, `ech`뿐이라 키 교환 방식이 없어요. Go의 `crypto/tls`는 Go 1.25부터 `ConnectionState.CurveID`로 알려 주고, HTTP/3도 quic-go가 같은 `crypto/tls` 상태를 요청에 넣어요. 그래서 그 값을 자리표시자로 옮기는 아주 작은 처리기를 만들었어요.

- 요청마다 `{hz.tls.group}`을 `tls.CurveID.String()` 값(`X25519MLKEM768`, `X25519`, `CurveP256` 등)으로 정하고 다음 처리기로 넘겨요. TLS가 아니거나 값이 0이면 빈 문자열이에요.
- 로그를 남기지도, 무엇을 저장하지도 않아요.
- 순서는 모듈이 스스로 정해요(`map` 앞, `tracing` 다음의 맨 앞). Caddyfile에 `order` 옵션이 필요 없고, `reverse_proxy`가 `handle` 안에 있어도 먼저 돌아요.
- `hz-server`는 이 값을 `HZ_TLS_GROUP_HEADER`로 읽어 `/diagnosis`에만 보여 줘요(신뢰하는 프록시에서 온 것만, 이름 형식이 맞는 것만, 봉인·저장·로그 없음).

Caddyfile에는 두 줄이 들어가요(`deploy/windows/Caddyfile.example`). `<사이트 이름>` 자리에는 여러분의 서비스 도메인을 적어요.

```caddyfile
<사이트 이름> {
	hz_tls_info
	reverse_proxy 127.0.0.1:4646 {
		# ... 다른 header_up 줄
		header_up X-Hz-Tls-Group {hz.tls.group}
	}
}
```

`hz-server.env`에는 `HZ_TLS_GROUP_HEADER=x-hz-tls-group`을 더해요.

## 시험

Go는 커밋 게이트에 들어 있지 않아요. 모듈을 고쳤다면 직접 돌려요(Go 1.26 이상, Windows의 기본 설치 위치는 `C:\Program Files\Go\bin`).

```powershell
cd deploy\caddy\hztls
go vet ./...
go test ./...
```

`TestCaddyPassesTheGroupOverHTTP1HTTP2AndHTTP3`는 이 모듈을 넣은 Caddy를 테스트 프로세스 안에서 `127.0.0.1`에 띄워(내부 인증 기관, `protocols h1 h2 h3`, `default_bind 127.0.0.1`) HTTP/1.1, HTTP/2, HTTP/3(quic-go 클라이언트)로 요청하고, `reverse_proxy`가 넘긴 `X-Hz-Tls-Group`이 기본 설정에서 `X25519MLKEM768`, 클라이언트가 고른 곡선에서는 `X25519`나 `CurveP256`인지, 방문자가 보낸 값은 덮어쓰는지 확인해요. `-short`면 건너뛰어요.

## 빌드

한 번만 xcaddy를 설치해요. 판은 `v0.4.7`로 고정이고, 스크립트는 `xcaddy version`이 다른 판을 말하면 빌드를 거절해요. 판을 올릴 때는 스크립트의 `$XcaddyVersion`과 이 줄을 함께 바꿔요.

```powershell
go install github.com/caddyserver/xcaddy/cmd/xcaddy@v0.4.7
```

그다음 PowerShell 7에서 저장소 밖의 폴더로 빌드해요. 바이너리는 커밋하지 않아요.

```powershell
.\deploy\caddy\Build-Caddy.ps1 -OutDir $env:USERPROFILE\caddy-hztls
```

- 기본은 운영 서버용 `windows/amd64`예요. Windows on Arm PC에서 시험할 파일은 `-Arch arm64`로 만들어요.
- xcaddy가 Go 모듈 프록시에서 Caddy와 Cloudflare 모듈을 받고(`sum.golang.org`로 검증) 이 폴더의 `hztls`를 넣어 빌드해요. 빌드는 따로 정한 환경에서 돌아요: `GOTOOLCHAIN=local`(설치된 Go만), `CGO_ENABLED=0`, `GOENV=off`(`go env -w`로 적어 둔 사용자 설정을 읽지 않아요), `GOSUMDB=sum.golang.org`. 체크섬 검사를 건너뛰게 하거나 빌드를 바꾸는 `GOFLAGS`, `GONOSUMDB`, `GONOSUMCHECK`, `GOINSECURE`, `GOPRIVATE`, `GOEXPERIMENT`, `GOAMD64`, `GOARM64`와 모든 `XCADDY_*` 변수(`XCADDY_GO_BUILD_FLAGS`, `XCADDY_DEBUG` 등)는 비우고, Go가 실제로 본 값을 확인한 뒤에 빌드해요. xcaddy v0.4.7은 `-trimpath -ldflags "-w -s"`로 빌드해요.
- 같은 Go, 같은 xcaddy, 같은 입력이면 같은 파일이 나와요. Go 1.27.4 windows/arm64와 xcaddy v0.4.7로 windows/amd64 파일을 두 번 빌드해 두 번 모두 SHA256 `78fc67c19fbf486b5f78b4035069659f561e87c72fade452b82515fb1d763e69`을 얻었고, 위 환경 설정을 더한 뒤 다시 빌드해도 같았어요. Go 판이 다르면 해시도 달라요.
- 결과는 `caddy.exe`와 `caddy.exe.sha256`(`<sha256>  caddy.exe`)이에요. 스크립트가 `caddy version`, `caddy list-modules --skip-standard`(두 모듈이 모두 있어야 해요)를 보여 주고, 새 파일로 `deploy/windows/Caddyfile.example`을 읽어 봐요(`caddy adapt`, 시작하거나 설정을 적용하지 않아요).
- Windows on Arm에서 amd64 Go 프로그램은 x64 에뮬레이션 아래에서 Go의 비동기 선점 때문에 시작하자마자 죽거나 멈춰요(실제 x64 서버와는 상관없어요). 그래서 Windows on Arm에서 amd64 파일을 확인할 때만 스크립트가 `GODEBUG=asyncpreemptoff=1`을 붙여요. 만든 파일은 같아요.
- 판을 올릴 때는 `-CaddyVersion`, `-CloudflareVersion`을 주고, `hztls\go.mod`도 같은 Caddy 판으로 올린 뒤(`go get github.com/caddyserver/caddy/v2@<판>`, `go mod tidy`) `go test ./...`를 다시 돌려요.

## 운영 서버에 놓기

1. 만든 `caddy.exe`와 `caddy.exe.sha256`을 서버로 옮기고 해시를 확인해요: `(Get-FileHash .\caddy.exe -Algorithm SHA256).Hash.ToLower()`.
2. HTTP/3 주소 감시 작업을 등록했다면 먼저 꺼요(`Disable-ScheduledTask -TaskPath '\46Hz\' -TaskName 'Caddy bind watch'`). 켜 둔 채면 멈춘 Caddy를 감시 작업이 다시 시작해요. 그다음 `Stop-Service caddy`, 지금 파일을 `C:\Caddy\caddy.exe.prev`로 옮기고 새 파일을 `C:\Caddy\caddy.exe`로 복사해요.
3. `C:\Caddy\caddy.exe list-modules --skip-standard`에 `dns.providers.cloudflare`와 `http.handlers.hz_tls_info`가 있는지, `C:\Caddy\caddy.exe adapt --config C:\Caddy\Caddyfile`이 오류 없이 끝나는지 확인하고 `Start-Service caddy`. (`adapt`는 파일을 읽기만 해요. `validate`를 관리자 계정으로 돌리면 그 계정의 폴더에 쓸모없는 ECH 열쇠를 만들어요.) 감시 작업을 껐다면 다시 켜고(`Enable-ScheduledTask`), 검사 작업으로 SYSTEM이 새 파일로 검사할 수 있는지 봐요(`Start-ScheduledTask -TaskPath '\46Hz\' -TaskName 'Caddy bind watch check'` 뒤 `LastTaskResult` 0, `CHECKLIST.md` 4절).
4. `https://<사이트 이름>/diagnosis`에서 키 교환 방식과 나머지 연결 정보를 확인해요. 문제가 있으면 `caddy.exe.prev`를 되돌려요.

모듈은 저장소와 같은 라이선스(AGPL-3.0-or-later)예요.
