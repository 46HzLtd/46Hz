# hz-seal: 출처 봉인 (쓰는 쪽, v4 순수 양자내성)

편지, 답장, 댓글을 제출할 때 모은 접속 정보(IP 주소, 출발 포트, User-Agent, 기기가 스스로 알린 모델과 OS, 요청이
도착한 서버 주소와 포트)를 서버의 순수 양자내성 서명 키(**FIPS 204 `ML-DSA-87`**)로 서명한 뒤, 대표의 순수 양자내성
공개 키(**FIPS 203 `ML-KEM-1024`**, **FIPS 205 `SLH-DSA-SHAKE-256s`** 루트 키로 결합 서명됨)로 바로 암호화합니다.
지운 문제 편지의 봉인 사본과 요청 묶음에 넣는 글도 같은 방식으로 봉인합니다. 서버에는 대표의 공개 키와 서버 자신의
서명 키만 있으므로 서버의 어떤 코드도 봉인을 열 수 없습니다.

v4 봉인 체계는 **고전 비대칭 암호를 단 한 곳도 쓰지 않는 순수 양자내성(Pure PQC) NIST Level 5 체계**입니다.

| 역할 | 알고리즘 | 표준 / 근거 |
| :-- | :-- | :-- |
| 기밀성 (키 캡슐화) | **`ML-KEM-1024`** + `HKDF-SHA-512` + `AES-256-GCM` | FIPS 203 (256-bit 양자 보안) |
| 서버 서명 도장 (기록·묶음 목록) | **`ML-DSA-87`** | FIPS 204 (256-bit 양자 보안) |
| 대표 루트 신원·키 결합·폐기 인증서 | **`SLH-DSA-SHAKE-256s`** | FIPS 205 (순수 해시 기반, 격자 가정 무의존) |
| 지문 | 도메인 분리 **SHA-256** (64자리 대문자 16진수) | 256-bit |

이 크레이트는 **쓰는 쪽**입니다. 공개 키 읽기와 검사(`SealKeys`), 서버 서명 키(`SealSigner`, 공개 쪽은 `SignerKey`),
봉인할 기록(`SealedOrigin`, `SealedRaw`, `SealedCopy`, `SealedText`)과 그 기록이 어느 줄의 것인지 밝히는 묶음 값(`OriginBinding`, `RawBinding` 등),
봉인(`SealKeys::seal`, `seal_raw`, `seal_copy`, `seal_text`), 연 기록의 서버 서명 확인(`verify_unwrapped`, `verify_unwrapped_raw` 등), 요청 묶음 확인
(`check_bundle`, `check_bundle_item`, `check_bundle_item_raw`, `disclosure_documents`), 봉인값의 수신자 헤더 읽기(`sealed_recipients`)가 있습니다.

봉인을 여는(복호화하는) 코드, 대표의 비밀 키를 받거나 읽거나 풀거나 만드는 코드는 이 크레이트에 **없습니다**
(`DecapsulationKey`, `slh_dsa::SigningKey`, `argon2`, `open_in_place`가 `src/`에 전혀 없습니다). 키를 만들고 봉인을
여는 일은 인터넷과 떨어진 열쇠 PC의 별도 프로그램 `hz-unseal`(`crates/hz-unseal`)이 합니다. 그 크레이트에는 아무것도
의존하지 않고, 서버와 함께 배포하지도 않습니다. 비상용으로 표준 SPKI/PKCS#8 PEM 키를 쓰는 **OpenSSL 3.5 이상**
(`openssl pkeyutl -decap` / `-verify`)으로도 독립 복호화·검증할 수 있습니다.

## 전송 형식 (`46hz-seal-v4`)

ASCII 포장(armor)한 JSON 봉투(`-----BEGIN 46HZ SEALED RECORD V4-----`)입니다.

- 수신자마다 FIPS 203 `ML-KEM-1024` 캡슐화 암호문(1,568B)과 `HKDF-SHA-512`로 유도한 키 래핑 키(`AES-256-GCM`,
  `46hz-v4-cek-wrap` AAD)로 감싼 32바이트 콘텐츠 암호화 키(CEK).
- 본문은 `AES-256-GCM`으로 암호화하며, 봉투 형식·알고리즘·논스·모든 수신자 목록을 AAD로 묶어 헤더 변조를 차단합니다.
- 복호화된 안쪽 페이로드(`46hz-signed-record-v4`)에는 서버의 FIPS 204 `ML-DSA-87` 서명(4,627B)과 1024바이트 단위로
  공백 패딩된 UTF-8 기록 JSON이 들어 있습니다.
- 고전 OpenPGP나 하이브리드 v3 봉인값은 `sealed_recipients`가 암호문구 입력 전에 식별하여 거부합니다.

봉인값 하나는 키 하나일 때 약 10.5 KB이고, 키가 둘일 때 약 12.7 KB입니다.

## 형식 태그

아래 v4 순수 양자내성 태그만 쓰고 읽습니다. 이전 태그(`46hz-origin-v1/v2/v3`, `46hz-copy-v1/v2`, `46hz-text-v1/v2`)는
모두 거부합니다.

| 기록 | 태그 |
| :-- | :-- |
| 출처 기록 | `46hz-origin-v4` |
| 원문 봉인 | `46hz-raw-v1` |
| 봉인 사본 | `46hz-copy-v4` (`46hz-copy-v3` 읽기 호환) |
| 묶음 글 | `46hz-text-v3` |
| 요청 묶음 | `46hz-bundle-v2` (`46hz-bundle-v1` 읽기 호환, 목록 서명은 `46HZ SERVER SIGNATURE V4` `ML-DSA-87`) |

## 받는 공개 키

`hz-unseal generate`가 만든 `-----BEGIN 46HZ SEAL PUBLIC KEY V4-----`(`public.asc`)만 받습니다. 키는 한두 개(`MAX_KEYS`
2)이고, 파일 하나에 키 하나입니다.

1. 비밀 키(`46HZ SEAL SECRET KEY V4`, `ENCRYPTED PRIVATE KEY`, `PRIVATE KEY`, `PGP PRIVATE KEY BLOCK`)는 거부합니다(`SecretKey`).
2. 예전 OpenPGP 공개 키(`PGP PUBLIC KEY BLOCK`)와 `ML-KEM-1024`가 아닌 암호화 키는 거부합니다(`ClassicalKey`).
3. 루트 키는 반드시 `SLH-DSA-SHAKE-256s`여야 하고, 정규 결합 문장(`46hz-v4-key-binding`)의 서명이 검증되어야 합니다.
4. 받기 전에 `ML-KEM-1024` 시험 캡슐화를 한 번 수행합니다.

## 시험

```powershell
cargo test -p hz-seal
cargo run -p hz-seal --example regenerate-fixtures   # v4 순수 양자내성 공개 키 시험 자료 다시 만들기
```

OpenSSL 3.5+ 독립 복호화·서명 검증 시험은 여는 쪽인 `hz-unseal`에 있습니다.

```bash
HZ_TEST_OPENSSL=openssl cargo test -p hz-unseal --test openssl_fallback
```
