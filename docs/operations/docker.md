# Docker와 Compose

컨테이너 이미지와 Compose로 띄우는 방법을 적었어요.

[문서 안내로 돌아가기](../../README.md#문서)

- **이미지 세 종** ([`docker/`](../../docker)): `Dockerfile.server` 기본 `server` 타깃 및 `--target api-only`, `Dockerfile.web`, `Dockerfile.indexer`
- 모두 비루트 사용자 실행, `HEALTHCHECK`, 비밀 값 미포함을 지키며 `linux/amd64` · `linux/arm64`로 크로스 컴파일돼요.
- [`compose.yaml`](../../compose.yaml)은 내장 UI를 포함한 `hz-server`와 PostgreSQL을 함께 띄우며 모든 공개 포트를 `127.0.0.1`에만 바인딩해요.

## 띄우기

```bash
cp .env.example .env
# .env에서 HZ_ENV=production과 POSTGRES_PASSWORD, HZ_MIGRATION_CODE_PEPPER, HZ_SESSION_SECRET, HZ_WEBAUTHN_*, HZ_SEAL_* 값을 채워요
mkdir -p config/seal
docker compose up -d --build
docker compose exec hz-server hz-server staff add <아이디> --role admin --name "<표시 이름>"
```

- **대표 표시와 대장 명령**도 같은 방식으로 실행해요: `docker compose exec hz-server hz-server staff representative <아이디>`, `... hz-server verify-register`, `... hz-server compliance report --half <연도>-H1|H2`.
- **선택 프로필**: `--profile web`(standalone Next.js 서버), `--profile indexer`(`./config/indexer`에 `indexer.toml`과 `servers.toml` 필요 — [`indexer.example.toml`](../../indexer.example.toml), [`servers.example.toml`](../../servers.example.toml) 복사).
- **외부 공개**: 앞단에 TLS 리버스 프록시를 두고 프록시 대역을 `HZ_TRUSTED_PROXIES`에 지정하세요(세부 설정은 [`compose.yaml`](../../compose.yaml) 주석 참고).
- **Linux 정적 musl 바이너리**(`x86_64`, `aarch64`) 빌드가 필요하면 `scripts/ci/build-linux-binaries.sh`를 실행하세요.

## 백업

Compose는 PostgreSQL을 쓰므로 `hz-server backup`이 거절해요.

- postgres 컨테이너 안에서 `pg_dump`로 덤프를 뜬 뒤 꺼내고 컨테이너 안의 덤프는 지워요.
- 덤프도 데이터베이스만큼 비공개로 두고 `backupRetentionDays`(기본 30일)가 지나면 지워요.
- 복원은 `pg_restore`로 해요.

```bash
docker compose exec postgres sh -c 'pg_dump -U "$POSTGRES_USER" -d "$POSTGRES_DB" --format=custom --file /tmp/46hz.dump'
docker compose cp postgres:/tmp/46hz.dump ./46hz-<연-월-일>.dump
docker compose exec postgres rm /tmp/46hz.dump
```

## 내장 SQLite 단독 컨테이너에서 옮겨 오기

내장 SQLite로 돌리던 단독 컨테이너(`/data/46hz.db`)에서 옮겨 올 때 쓰는 순서예요.

- `hz-server` 서비스를 띄우기 **전에** `postgres` 서비스만 먼저 시작하고, 옛 컨테이너를 멈춘 뒤 옛 데이터 볼륨을 붙여 한 번 옮겨요.
- Compose는 `HZ_DB_ENGINE=postgres`로 고정이라 `--from`이 꼭 있어야 해요.
- 이 명령은 자기 컨테이너 안에서만 서버가 도는지 확인하니, 옛 컨테이너는 직접 멈춰야 해요.
- `hz-server` 서비스가 한 번이라도 그 데이터베이스로 시작했다면 서버가 넣은 줄 때문에 더 이상 비어 있지 않아서 거절해요.
- `.env`의 페퍼, 세션 비밀, 설정 암호화 열쇠, `HZ_WEBAUTHN_*`, 봉인 열쇠는 옛 컨테이너와 같은 값을 써요.
- 하는 일과 옮긴 뒤 확인은 [PostgreSQL로 옮기기](maintenance.md)에 있어요.

```bash
docker compose up -d postgres
docker compose run --rm -v <옛 데이터 볼륨>:/source hz-server transfer --from /source/46hz.db --dry-run
docker compose run --rm -v <옛 데이터 볼륨>:/source hz-server transfer --from /source/46hz.db
docker compose up -d
```
