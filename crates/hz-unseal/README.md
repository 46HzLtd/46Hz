# hz-unseal: 통합 봉인 해제 도구 (열쇠 PC, v4 순수 양자내성)

대표의 인터넷과 떨어진 열쇠 PC에서 쓰는 프로그램입니다. 순수 양자내성 v4 출처 봉인용 열쇠(**FIPS 205
`SLH-DSA-SHAKE-256s` 루트 + FIPS 203 `ML-KEM-1024` 암호화 키**)를 만들고 지키며(`generate`, `key-info`,
`export-public`, `backup`, `practice`), 서버가 **FIPS 204 `ML-DSA-87`**로 서명하고 봉인한 출처 기록(`46hz-origin-v4`),
원문 봉인(`46hz-raw-v1`), 지운 문제 편지의 봉인 사본(`46hz-copy-v4`, 기존 `v3` 호환), 기관 요청에 따라 서버가 내보낸 묶음(`46hz-bundle-v2`, 기존 `v1` 호환, 글은 `46hz-text-v3` 및 원문 `46hz-raw-v1`)을
메모리 안에서 열고 서버 서명과 묶인 값을 모두 확인합니다(`open`, `bundle-info`, `open --bundle`). 열쇠 PC 앱
`Hz46.Unseal`이 이 프로그램을 `--json`으로 부릅니다.

## 경계

- 46Hz에서 비밀 키를 받거나 풀거나 만드는 프로그램, 봉인을 복호화하는 프로그램은 이것 하나뿐입니다. 서버 쪽
  `hz-seal`은 봉인을 쓰는 쪽만 맡습니다.
- 바이너리 전용 크레이트입니다(`src/lib.rs` 없음). 어떤 크레이트도 이것에 의존하지 않고, `[workspace.dependencies]`에도
  없습니다(`scripts/workspace_boundaries.test.ts`가 지킵니다).
- 서버 zip, 컨테이너 이미지, Linux tarball에 들어가지 않습니다. 열쇠 PC 키트로만 나갑니다.
- 네트워크 코드와 로그 파일이 없습니다.

## 명령

| 명령 | 비밀 키 | 하는 일 |
| :-- | :-- | :-- |
| `generate --out <dir> --user-id <text>` | 만듦 | 새 순수 양자내성 v4 열쇠를 만들어 빈(또는 새) 폴더에 다섯 파일을 씁니다. 끝에 처음부터 끝까지 스스로 확인합니다 |
| `key-info <secret.asc>` | 파일만, 암호문구 없음 | 지문, 사용자 ID, 만든 때, 알고리즘, Argon2id+AES-256-GCM 보호 방식. 손상되었거나 보호되지 않았거나 다르게 보호된 파일은 거부합니다 |
| `key-check <public.asc> [<second.asc>]` | 없음 | 서버와 같은 규칙으로 공개 키를 확인합니다(순수 양자내성 v4 열쇠만) |
| `export-public <secret.asc> --out <file>` | 파일만 | 공개 쪽을 다시 씁니다 |
| `backup <secret.asc> --out <dir>` | 암호문구 | 두 번째 드라이브로 다섯 파일을 바이트 그대로 복사하고 SHA-256을 비교한 뒤, 복사본으로 `practice`를 합니다. 원본 옆에 없는 파일(`secret-openssl.pem` 포함)은 열쇠에서 새로 씁니다 |
| `practice <secret.asc>` | 암호문구 | 복원 연습: 견본을 열쇠의 공개 쪽으로 봉인하고 메모리에서 열어 확인한 뒤, 옆의 `secret-openssl.pem`이 같은 ML-KEM-1024 열쇠를 담는지 확인합니다. 아무것도 쓰지 않습니다 |
| `open <sealed.asc> --secret <s> --signer <signer.asc> --expect <kind>:<id> [--binding <f>] [--body <f>] [--out <f>]` | 암호문구 | 봉인값 하나를 열고 서버 ML-DSA-87 서명, 요청에 적힌 대상, 묶음 값, 본문을 확인합니다. `--out`에 확인한 기록을 씁니다 |
| `bundle-info <bundle.json> --signer <signer.asc>` | 없음 | 묶음 목록의 서명, 요청 정보, 항목마다 봉인된 열쇠(`encryptedTo`) |
| `open --bundle <bundle.json> --signer <s> --secret <s> --out <dir> [--lang <locale>]` | 암호문구 | 모든 항목을 한 번의 잠금 해제로 열고 서명된 목록과 대조합니다. 모두 맞을 때만 확인한 기록, 제공 문서, 제18조 제5항 요청서 초안, 수령증을 씁니다(전부 아니면 하나도 쓰지 않음). 본인이 요청한 묶음(`SUBJECT_REQUEST`)이면 기록과 답변서(`answer.txt`)만 쓰고, 옛 봉인 사본에 든 다른 사람의 글은 뺍니다 |
| `signer-check <signer.asc>` | 없음 | 서버 ML-DSA-87 서명 공개 키와 그 지문 |
| `selftest` | 없음 | 보호된 임시 열쇠로 네 형식(`origin`·`raw`·`copy`·`text`)과 묶음을 메모리에서 봉인, 열기, 확인하고 `secret-openssl.pem`을 만들고 다시 엽니다 |
| `check`, `bundle-unpack`, `check --bundle --opened` | 없음 | OpenSSL 3.5+ 비상 복구 경로: `bundle-unpack`이 암호문과 메타데이터를 꺼내고, `check`가 복호화된 `*.inner.json`을 검증합니다 |

`--json`을 붙이면 어떤 명령이든 JSON 객체 하나를 출력합니다(`hz-unseal-v3`). 종료 코드는 성공 0, 실패 1, 사용법 오류
2입니다. 출력 파일은 언제나 새로 만들고 계정 소유자만 열 수 있게 하며(`hz_platform::private_fs`), 있는 파일은 절대 덮어쓰지
않습니다. FAT·exFAT 드라이브는 권한을 저장하지 못하므로 경고만 하고 씁니다(`secret.asc`와 `secret-openssl.pem`은
암호문구로 보호됩니다).

암호문구는 콘솔에서 화면에 보이지 않게 묻습니다. `--passphrase-stdin`을 붙이면 표준 입력에서 한 줄로 읽습니다(`generate`는 두
줄). 인자, 파일, 환경 변수로는 받지 않습니다. 열쇠 PC 앱은 이 방법으로만 넘깁니다.

연 값(주소, User-Agent, 기기, OS, 서버 주소, 글)은 `--out` 파일에만 들어가고 화면이나 JSON에는 나오지 않습니다.

## `generate`가 쓰는 다섯 파일

| 파일 | 내용 | 어디에 |
| :-- | :-- | :-- |
| `secret.asc` | 비밀 키(`46hz-seal-secret-v4`). `SLH-DSA-SHAKE-256s` 루트 키 + `ML-KEM-1024` 암호화 키(만료 없음). 고정된 `Argon2id`(v19, 65,536 KiB, t=3, p=1, 16B 솔트) + `AES-256-GCM`(전체 헤더 AAD) + `integritySha256`으로 보호합니다 | USB 두 개 |
| `secret-openssl.pem` | OpenSSL 3.5+ 비상 사본. `ML-KEM-1024` 복호화 키의 표준 암호화 PKCS#8 PEM(`-----BEGIN ENCRYPTED PRIVATE KEY-----`, 같은 암호문구). `hz-unseal`이 없을 때 OpenSSL 3.5 이상으로 독립 복호화하는 비상 경로에만 씁니다 | USB 두 개 |
| `public.asc` | 공개 키(`46hz-seal-public-v4`). 서버의 `HZ_SEAL_PUBLIC_KEYS`가 가리킬 파일 | 서버로 |
| `revocation.asc` | 폐기 인증서(`46hz-seal-revocation-v4`). `SLH-DSA-SHAKE-256s` 루트 키로 서명했고 첫 armor 줄 앞에 `:`가 있어 실수로 쓰지 못합니다 | USB 두 개 |
| `fingerprint.txt` | 지문 카드 문구(루트·암호화 키의 64자리 SHA-256 지문, 만든 때, 알고리즘) | 손으로 옮겨 적고 서버 쪽 확인에 씀 |

열쇠 PC 밖으로 나가는 것은 `public.asc`와 `fingerprint.txt`뿐입니다.

## OpenSSL 3.5+ 비상 복구 경로

`hz-unseal` 없이도 표준 **OpenSSL 3.5 이상**(FIPS 203 `ML-KEM-1024`, FIPS 204 `ML-DSA-87`, FIPS 205 `SLH-DSA-SHAKE-256s`
기본 지원)으로 `secret-openssl.pem`을 사용해 독립 복호화·서명 검증을 수행할 수 있습니다.

1. `hz-unseal bundle-unpack <bundle.json> --signer <signer.asc> --out <items>`로 각 항목의 `*.r0.kem.ct.bin`, `*.meta.json`,
   `seal-signer.spki.pem`을 꺼냅니다.
2. `openssl pkeyutl -decap -inkey secret-openssl.pem -in <item>.r0.kem.ct.bin -out <item>.ss.bin`으로 32바이트 공유 비밀을
   복원합니다.
3. `HKDF-SHA-512`로 KEK를 유도하고 `AES-256-GCM`으로 CEK와 본문을 복호화해 `<item>.inner.json`을 씁니다.
4. `hz-unseal check --bundle ... --opened <items> --out <docs>` 또는 `openssl pkeyutl -verify -pubin -inkey seal-signer.spki.pem -rawin`으로
   서버 서명과 목록을 확인합니다.

## 시험

```bash
cargo test -p hz-unseal --locked
```

OpenSSL 3.5+ 독립 복호화·서명 검증 시험(WSL2 등 OpenSSL >= 3.5 환경):

```bash
HZ_TEST_OPENSSL=openssl cargo test -p hz-unseal --test openssl_fallback
```
