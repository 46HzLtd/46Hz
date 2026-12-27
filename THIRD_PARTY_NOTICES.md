# 46Hz — 라이선스 및 제3자 오픈소스 고지

## 1. 46Hz 핵심 소프트웨어 라이선스

- **프로젝트**: 46Hz (`46hz`)
- **라이선스**: GNU Affero General Public License v3.0 이상 (`AGPL-3.0-or-later`)
- **전문**: [`LICENSE`](./LICENSE) 또는 <https://www.gnu.org/licenses/agpl-3.0.html>

---

## 2. 번들 글꼴 라이선스 (`apps/web/fonts`)

웹 클라이언트는 **네이버(NAVER Corp.)**와 **네이버 문화재단**이 제공하는 아래 글꼴과, 간체 중국어용
**Resource Han Rounded SC**(SIL OFL 1.1, 아래 2.1)를 번들해 사용합니다. 이 글꼴은 웹 정적 export에 들어가므로
`embed-web` 기능으로 빌드한 `hz-server`에도 포함됩니다. MAUI 앱과 WinUI 3 Windows 앱도 같은 파일을 복사하지 않고
연결해 앱 패키지에 넣습니다. 네이버 글꼴은 일부 굵기만(MAUI 앱은 나눔스퀘어라운드 Regular·Bold·ExtraBold, WinUI 앱은
Bold·ExtraBold, 두 앱 모두 마루 부리 Regular·SemiBold), Resource Han Rounded SC는 TrueType 두 굵기를 넣고, 두 앱 모두
글꼴의 라이선스 파일을 함께 넣습니다. 네이버 글꼴의 저작권 안내와 라이선스 전문(SIL OFL 1.1)은
[`apps/web/fonts/LICENSE.txt`](./apps/web/fonts/LICENSE.txt)에 있습니다.

- **나눔스퀘어라운드 (NanumSquareRound)**: 전체 UI·인터페이스 서체
  - `apps/web/fonts/NanumSquareRoundOTFR.otf`, `.woff2` (Regular, 400)
  - `apps/web/fonts/NanumSquareRoundOTFB.otf`, `.woff2` (Bold, 700)
  - `apps/web/fonts/NanumSquareRoundOTFEB.otf`, `.woff2` (ExtraBold, 800)
- **마루 부리 (MaruBuri)**: 편지·답장·본문 편지지 서체
  - `apps/web/fonts/MaruBuri-Regular.otf`, `.woff2` (Regular, 400)
  - `apps/web/fonts/MaruBuri-SemiBold.otf`, `.woff2` (SemiBold, 600)
  - `apps/web/fonts/MaruBuri-Bold.otf`, `.woff2` (Bold, 700)
- **형식**: 앱은 네이버가 배포한 OTF를 그대로 쓰고, 웹은 같은 파일을 WOFF2로만 바꾼 사본을 씁니다(글자 모양·글자 수·이름
  ·저작권 기록은 같고 압축 형식만 다릅니다). 바꾸는 스크립트는
  [`scripts/fonts/build_brand_woff2.py`](./scripts/fonts/build_brand_woff2.py)이고, 표를 하나씩 원본과 비교합니다. 웹은
  쓰지 않는 가는 굵기(나눔스퀘어라운드 Light, 마루 부리 ExtraLight·Light)를 싣지 않습니다.

### 네이버 글꼴 저작권 안내 (NAVER Font Copyright Notice)

> 네이버에서 제작한 나눔 글꼴과 마루 부리 글꼴, 클로바 나눔손글씨(이하 네이버 글꼴)의 지적 재산권은 네이버와 네이버 문화재단에 있습니다.  
> 네이버 글꼴은 개인 및 기업 사용자를 포함한 모든 사용자에게 무료로 제공되며 글꼴 자체를 유료로 판매하는 것을 제외한 상업적인 사용이 가능합니다.  
>
> 네이버 글꼴은 본 저작권 안내와 라이선스 전문을 포함해서 다른 소프트웨어와 번들하거나 재배포 또는 판매가 가능하고 자유롭게 수정, 재배포하실 수 있습니다.  
> 네이버 글꼴 라이선스 전문을 포함하기 어려울 경우 출처 표기를 권장합니다. 예) 이 페이지에는 네이버에서 제공한 나눔 고딕 글꼴이 적용되어 있습니다.  
>
> 네이버 글꼴을 사용한 인쇄물, 광고물(온라인 포함)의 이미지는 나눔 글꼴 프로모션을 위해 활용될 수 있습니다.  
> 이를 원치 않는 사용자는 언제든지 당사에 요청하실 수 있습니다.  
>
> 정확한 사용 조건은 [네이버 나눔 글꼴 라이선스 전문](https://help.naver.com/service/30016/contents/18088?osType=PC&lang=ko)을 참고하시기 바랍니다.  
> 네이버 마루 부리 글꼴과 클로바 나눔손글씨도 나눔 글꼴과 같은 오픈 라이선스 글꼴로 동일한 저작권 규정을 적용받습니다.

### 2.1 Resource Han Rounded SC (SIL Open Font License 1.1)

간체 중국어 글자는 [Resource Han Rounded](https://github.com/CyanoHao/Resource-Han-Rounded)(资源圆体, Cyano Hao)의
SC 판으로 그립니다. Adobe의 Source Han Sans(본고딕)를 둥글게 다듬은 글꼴입니다.

```
Copyright © 2018—2022 Cyano Hao.
Portions © 2014-2021 Adobe (http://www.adobe.com/), with Reserved Font Name 'Source'.
This Font Software is licensed under the SIL Open Font License, Version 1.1.
```

- **파일 (수정본, OFL의 Modified Version)**: 웹은 woff2, 앱은 TrueType
  - `apps/web/fonts/ResourceHanRoundedSC-Regular.ttf`, `.woff2` (Regular, 400)
  - `apps/web/fonts/ResourceHanRoundedSC-Bold.ttf`, `.woff2` (Bold, 700)
- **수정 내용**: 만드는 스크립트는 [`scripts/fonts/build_resource_han_rounded.py`](./scripts/fonts/build_resource_han_rounded.py)입니다.
  - 원본 가변 글꼴(ResourceHanRoundedSC-VF.otf)에서 GB2312 한자 6,763자, 중국어 화면 문자열에 쓰인 한자, 중국어 전각
    문장부호 、。，：；！？（）만 남겼습니다.
  - OpenType 기능은 ccmp·liga·calt·rlig·rvrn만 남기고, GPOS(문장부호 간격 조정)는 뺐습니다.
  - 완전히 둥근(ROND 100) Regular·Bold 두 굵기로 고정한 뒤 TrueType으로 다시 만들었습니다. 왼쪽 여백은 새 윤곽에서
    다시 계산했습니다.
  - 세로 지표(hhea)는 표의 문자 em 상자에 맞추고, 남은 줄 높이를 줄 간격(lineGap)으로 두었습니다.
  - name·OS/2 테이블을 다시 만들었습니다. 패밀리·스타일 이름을 새로 쓰고 고유 ID에 "46Hz subset"을 붙였으며, 굵기,
    PANOSE 굵기, 코드 페이지(936)를 바꿨습니다. 저작권·라이선스·디자이너 기록은 원본 그대로입니다.
- **저작권 고지와 라이선스**: 글꼴 파일의 name 테이블에 원본의 저작권(0번), 라이선스 설명과 주소(13·14번),
  디자이너(9번)를 그대로 유지합니다. 라이선스 전문은
  [`apps/web/fonts/OFL-ResourceHanRounded.txt`](./apps/web/fonts/OFL-ResourceHanRounded.txt)에 있습니다. WinUI 앱
  패키지(`Assets/Fonts`)와 Android APK(`assets/licenses`), 웹 이미지에는 이 파일이 글꼴과 함께 들어가고, 웹 클라이언트는
  `/licenses` 페이지에 전문을 실어서 정적 export와 `embed-web` `hz-server`에도 함께 담깁니다.
- **예약 글꼴 이름(Reserved Font Name)**: Adobe의 `Source`뿐이므로 수정본도 이름 "Resource Han Rounded SC"를
  유지합니다. 수정본 역시 SIL OFL 1.1로만 배포됩니다.

---

## 3. 오픈소스 라이브러리와 도구

아래 표는 **직접 의존성**만 담습니다. 전이 의존성은 `Cargo.lock`, `package-lock.json`, NuGet 복원 결과에 버전이
고정되어 있으며, 각 패키지의 라이선스는 `cargo metadata`, `npm ls --all`, NuGet 패키지 메타데이터로 확인할 수
있습니다. Apache-2.0만 적용되는 항목(`rpassword`, `ring`의 일부, `SQLitePCLRaw.core`, Material Symbols 등)을 위한
Apache License 2.0 전문은 [`LICENSES/Apache-2.0.txt`](./LICENSES/Apache-2.0.txt)에 있습니다.

### 3.1 Rust 크레이트 (`hz-server`, `hz-indexer`, 열쇠 PC 키트의 `hz-unseal` 및 워크스페이스 크레이트)

`hz-unseal`은 대표의 오프라인 열쇠 PC에서만 쓰는 봉인 해제 도구로, 서버 zip이 아니라 열쇠 PC 키트
(`npm run package:keypc`)에 이 고지와 함께 들어갑니다.

| 크레이트 | 버전 | 라이선스 | 저장소 |
| :--- | :--- | :--- | :--- |
| `argon2` (`hz-unseal` 전용) | `0.6.0` | MIT OR Apache-2.0 | <https://github.com/RustCrypto/password-hashes> |
| `async-trait` | `0.1.92` | MIT OR Apache-2.0 | <https://github.com/dtolnay/async-trait> |
| `axum` | `0.8.9` | MIT | <https://github.com/tokio-rs/axum> |
| `base64` | `0.22.1` | MIT OR Apache-2.0 | <https://github.com/marshallpierce/rust-base64> |
| `chrono` | `0.4.45` | MIT OR Apache-2.0 | <https://github.com/chronotope/chrono> |
| `chrono-tz` | `0.10.4` | MIT OR Apache-2.0 | <https://github.com/chronotope/chrono-tz> |
| `cuid2` | `0.1.6` | MIT | <https://github.com/mplanchard/cuid-rust> |
| `fancy-regex` | `0.14.0` | MIT | <https://github.com/fancy-regex/fancy-regex> |
| `futures` | `0.3.34` | MIT OR Apache-2.0 | <https://github.com/rust-lang/futures-rs> |
| `getrandom` | `0.4.3` | MIT OR Apache-2.0 | <https://github.com/rust-random/getrandom> |
| `hex` | `0.4.3` | MIT OR Apache-2.0 | <https://github.com/KokaKiwi/rust-hex> |
| `http-body-util` | `0.1.5` | MIT | <https://github.com/hyperium/http-body> |
| `hyper` | `1.12.0` | MIT | <https://github.com/hyperium/hyper> |
| `hyper-util` | `0.1.21` | MIT | <https://github.com/hyperium/hyper-util> |
| `mime_guess` | `2.0.5` | MIT | <https://github.com/abonander/mime_guess> |
| `ml-dsa` (`hz-seal`, `hz-unseal`) | `0.1.2` | MIT OR Apache-2.0 | <https://github.com/RustCrypto/signatures> |
| `ml-kem` (`hz-seal`, `hz-unseal`) | `0.3.4` | MIT OR Apache-2.0 | <https://github.com/RustCrypto/KEMs> |
| `pkcs8` (`hz-seal`, `hz-unseal`) | `0.11.0` | MIT OR Apache-2.0 | <https://github.com/RustCrypto/formats> |
| `qrcodegen` (`hz-server`) | `1.8.0` | MIT | <https://github.com/nayuki/QR-Code-generator> |
| `rand_core` | `0.10.1` | MIT OR Apache-2.0 | <https://github.com/rust-random/rand> |
| `regex` | `1.13.1` | MIT OR Apache-2.0 | <https://github.com/rust-lang/regex> |
| `reqwest` | `0.12.28` | MIT OR Apache-2.0 | <https://github.com/seanmonstar/reqwest> |
| `ring` | `0.17.14` | Apache-2.0 AND ISC | <https://github.com/briansmith/ring> |
| `rpassword` (`hz-unseal` 전용) | `7.5.5` | Apache-2.0 | <https://github.com/conradkleinespel/rpassword> |
| `rust-embed` (`embed-web` 기능) | `8.13.0` | MIT | <https://pyrossh.dev/repos/rust-embed> |
| `serde` | `1.0.229` | MIT OR Apache-2.0 | <https://github.com/serde-rs/serde> |
| `serde_json` | `1.0.154` | MIT OR Apache-2.0 | <https://github.com/serde-rs/json> |
| `slh-dsa` (`hz-seal`, `hz-unseal`) | `0.2.0-rc.5` | MIT OR Apache-2.0 | <https://github.com/RustCrypto/signatures> |
| `sqlx` | `0.8.6` | MIT OR Apache-2.0 | <https://github.com/launchbadge/sqlx> |
| `tempfile` | `3.27.0` | MIT OR Apache-2.0 | <https://github.com/Stebalien/tempfile> |
| `thiserror` | `2.0.21` | MIT OR Apache-2.0 | <https://github.com/dtolnay/thiserror> |
| `tokio` | `1.54.1` | MIT | <https://github.com/tokio-rs/tokio> |
| `toml` | `0.9.12` | MIT OR Apache-2.0 | <https://github.com/toml-rs/toml> |
| `tower` | `0.5.3` | MIT | <https://github.com/tower-rs/tower> |
| `tower-http` | `0.6.11` | MIT | <https://github.com/tower-rs/tower-http> |
| `tracing` | `0.1.44` | MIT | <https://github.com/tokio-rs/tracing> |
| `tracing-subscriber` | `0.3.23` | MIT | <https://github.com/tokio-rs/tracing> |
| `unicode-normalization` | `0.1.26` | (MIT OR Apache-2.0) AND Unicode-3.0 | <https://github.com/unicode-rs/unicode-normalization> |
| `url` | `2.5.8` | MIT OR Apache-2.0 | <https://github.com/servo/rust-url> |
| `utoipa` | `5.5.0` | MIT OR Apache-2.0 | <https://github.com/juhaku/utoipa> |
| `windows-service` (Windows 전용) | `0.8.1` | MIT OR Apache-2.0 | <https://github.com/mullvad/windows-service-rs> |
| `windows-sys` (Windows 전용) | `0.61.2` | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| `zeroize` (`hz-seal`, `hz-unseal`) | `1.9.1` | Apache-2.0 OR MIT | <https://github.com/RustCrypto/utils> |

순수 양자 내성 v4 봉인(`hz-seal`, `hz-unseal`)은 RustCrypto의 표준 구현인 `ml-kem` `0.3.4`(FIPS 203 ML-KEM-1024),
`ml-dsa` `0.1.2`(FIPS 204 ML-DSA-87, RUSTSEC-2025-0144/CVE-2026-22705 수정 완료 버전), `slh-dsa` `0.2.0-rc.5`
(FIPS 205 SLH-DSA-SHAKE-256s), `pkcs8` `0.11.0`, 그리고 열쇠 PC 전용 `argon2` `0.6.0`을 직접 사용합니다. 예전 `pgp`
(rPGP)와 `ml-dsa` `0.0.4`는 의존성 그래프에서 완전히 제거되었습니다.

배포하는 바이너리(`hz-server`, `hz-indexer`, 열쇠 PC 키트의 `hz-unseal`)에 들어가는 전이 의존성 가운데 아래
크레이트는 BSD-3-Clause 라이선스입니다(`matchit`은 MIT와 BSD-3-Clause를 함께 따릅니다). 바이너리 배포에 저작권
고지와 조건을 함께 실어야 하므로 여기에 옮깁니다.

- `subtle` `2.6.1`: Copyright (c) 2016-2017 Isis Agora Lovecruft, Henry de Valence. Copyright (c) 2016-2024 Isis Agora
  Lovecruft. <https://github.com/dalek-cryptography/subtle>
- `matchit` `0.8.4` (`axum`의 경로 처리, `hz-server`·`hz-indexer`): MIT(Copyright (c) 2022 Ibraheem Ahmed)이고, 그
  바탕이 된 httprouter 부분은 BSD-3-Clause입니다: Copyright (c) 2013, Julien Schmidt. All rights reserved.
  <https://github.com/ibraheemdev/matchit>

```text
Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

1. Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright
notice, this list of conditions and the following disclaimer in the
documentation and/or other materials provided with the distribution.

3. Neither the name of the copyright holder nor the names of its
contributors may be used to endorse or promote products derived from
this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS
IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED
TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A
PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED
TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR
PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF
LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING
NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

### 3.2 웹 클라이언트 (`apps/web`, npm)

| 패키지 | 버전 | 라이선스 | 저장소 | 용도 |
| :--- | :--- | :--- | :--- | :--- |
| `next` | `16.4.6` | MIT | <https://github.com/vercel/next.js> | 런타임 |
| `react` / `react-dom` | `19.3.0` | MIT | <https://github.com/react/react> | 런타임 |
| `lucide-react` | `1.55.0` | ISC | <https://github.com/lucide-icons/lucide> | 런타임 (아이콘) |
| `tailwindcss` / `@tailwindcss/postcss` | `4.3.3` | MIT | <https://github.com/tailwindlabs/tailwindcss> | 빌드 |
| `postcss` | `8.5.32` | MIT | <https://github.com/postcss/postcss> | 빌드 |
| `typescript` | `7.0.2` | Apache-2.0 | <https://github.com/microsoft/TypeScript> | 빌드·타입 검사 |
| `vitest` | `5.0.4` | MIT | <https://github.com/vitest-dev/vitest> | 테스트 |
| `jsdom` | `30.1.3` | MIT | <https://github.com/jsdom/jsdom> | 테스트 |
| `@types/node`, `@types/react`, `@types/react-dom` | `26.6.5`, `19.3.0`, `19.3.0` | MIT | <https://github.com/DefinitelyTyped/DefinitelyTyped> | 타입 정의 |
| `@material/material-color-utilities` (루트) | `0.3.0` | Apache-2.0 | <https://github.com/material-foundation/material-color-utilities> | 토큰 도구 (`npm run tokens:m3`, `npm run codegen`의 WinUI 액센트 램프) |

### 3.3 네이티브 클라이언트 (`apps/native`, NuGet)

| 패키지 | 버전 | 라이선스 | 저장소 |
| :--- | :--- | :--- | :--- |
| `Microsoft.Maui.Controls` | `11.0.10` | MIT | <https://github.com/dotnet/maui> |
| `CommunityToolkit.Maui` | `17.0.0` | MIT | <https://github.com/CommunityToolkit/Maui> |
| `CommunityToolkit.Mvvm` | `8.4.2` | MIT | <https://github.com/CommunityToolkit/dotnet> |
| `Microsoft.Extensions.DependencyInjection` | `11.0.0` | MIT | <https://github.com/dotnet/runtime> |
| `Microsoft.Extensions.Http` | `11.0.0` | MIT | <https://github.com/dotnet/runtime> |
| `Microsoft.Extensions.Http.Resilience` | `11.0.0` | MIT | <https://github.com/dotnet/extensions> |
| `BouncyCastle.Cryptography` | `2.6.2` | MIT | <https://github.com/bcgit/bc-csharp> |
| `sqlite-net-base` | `1.9.172` | MIT | <https://github.com/praeclarum/sqlite-net> |
| `SQLite3MC.PCLRaw.bundle`, `SQLite3MC.PCLRaw.provider`, `SQLite3MC.PCLRaw.lib` | `2.6.1` | MIT | <https://github.com/utelle/SQLite3MultipleCiphers-NuGet> |
| `SQLitePCLRaw.core` (`SQLite3MC.PCLRaw.provider`가 가져와요) | `3.0.2` | Apache-2.0 | <https://github.com/ericsink/SQLitePCL.raw> |
| `Xamarin.Google.Android.Material` (Android, Material Components, MAUI 11이 가져와요) | `1.14.0.5` | MIT AND Apache-2.0 | <https://github.com/dotnet/android-libraries> |
| `Microsoft.WindowsAppSDK` (WinUI 앱) | `2.6.5` | Microsoft 소프트웨어 사용 조건(Windows App SDK, 앱과 함께 재배포하는 런타임) | <https://github.com/microsoft/windowsappsdk> |
| `Microsoft.Windows.SDK.BuildTools` (WinUI 앱, 빌드 도구) | `10.0.28000.2957` | Microsoft 소프트웨어 사용 조건(Windows SDK) | <https://aka.ms/WinSDKProjectURL> |
| `CommunityToolkit.WinUI.Controls.SettingsControls` (WinUI 앱) | `8.2.251219` | MIT | <https://github.com/CommunityToolkit/Windows> |
| `xunit`, `xunit.runner.visualstudio` (테스트) | `2.9.3`, `3.1.5` | Apache-2.0 | <https://github.com/xunit/xunit> |
| `Microsoft.NET.Test.Sdk` (테스트) | `18.11.0` | MIT | <https://github.com/microsoft/vstest> |

### 3.4 함께 빌드되는 C 라이브러리

| 라이브러리 | 포함 위치 | 라이선스 |
| :--- | :--- | :--- |
| SQLite | `hz-server`(`sqlx`의 번들 `libsqlite3-sys` 0.30.1) | 퍼블릭 도메인 (<https://sqlite.org/copyright.html>) |
| BoringSSL에서 온 `ring`의 암호 코드 | `hz-server`, `hz-indexer`, `hz-unseal` | ISC 및 Apache-2.0 (위 `ring` 항목) |
| SQLite3 Multiple Ciphers 2.6.1 (SQLite 3.54.0 포함) | Android·Windows 앱의 소장함(`SQLite3MC.PCLRaw.lib`) | MIT (<https://github.com/utelle/SQLite3MultipleCiphers>). 그 안의 SQLite와 ChaCha20-Poly1305·PBKDF2·MD5·SHA-1 구현은 퍼블릭 도메인 (<https://sqlite.org/copyright.html>), SHA-2 구현(`sha2.c`)은 BSD-3-Clause (아래 고지) |
| musl libc 1.2.5 | Linux 릴리스 바이너리 `hz-server`, `hz-indexer`(정적 링크) | MIT (<https://musl.libc.org>) |

Linux 릴리스 바이너리는 musl을 정적으로 링크합니다. 전체 저작권·라이선스 고지는 바이너리 옆에 `musl-COPYRIGHT`로
함께 배포합니다.

SQLite3 Multiple Ciphers의 네이티브 라이브러리(`libsqlite3mc.so`, `sqlite3mc.dll`)에 들어가는 SHA-2 구현은
BSD-3-Clause 라이선스입니다. 바이너리 배포에 저작권 고지와 조건을 함께 실어야 하므로 여기에 옮깁니다.
<https://github.com/utelle/SQLite3MultipleCiphers/blob/v2.6.1/src/sha2.c>

```text
FIPS 180-2 SHA-224/256/384/512 implementation

Copyright (C) 2005, 2007 Olivier Gay <olivier.gay@a3.epfl.ch>
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions
are met:
1. Redistributions of source code must retain the above copyright
   notice, this list of conditions and the following disclaimer.
2. Redistributions in binary form must reproduce the above copyright
   notice, this list of conditions and the following disclaimer in the
   documentation and/or other materials provided with the distribution.
3. Neither the name of the project nor the names of its contributors
   may be used to endorse or promote products derived from this software
   without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE PROJECT AND CONTRIBUTORS ``AS IS'' AND
ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
ARE DISCLAIMED.  IN NO EVENT SHALL THE PROJECT OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS
OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION)
HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT
LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY
OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF
SUCH DAMAGE.
```

### 3.5 아이콘

| 자료 | 포함 위치 | 라이선스 |
| :--- | :--- | :--- |
| Material Symbols Rounded (Google) | MAUI 앱의 내비게이션 아이콘 SVG (`apps/native/maui/Resources/Images`), WinUI 앱의 EXIT 글리프 (`apps/native/winui/Controls/ExitButton.cs`) | Apache-2.0 (<https://github.com/google/material-design-icons>), 전문 [`LICENSES/Apache-2.0.txt`](./LICENSES/Apache-2.0.txt) |

### 3.6 단어 목록

| 자료 | 포함 위치 | 라이선스 |
| :--- | :--- | :--- |
| EFF Large Wordlist for Passphrases (Electronic Frontier Foundation, 2016) | `crates/hz-core/src/staff_words.txt`: 원본 7,776개 가운데 영문 소문자 3~8자인 6,216개만 골라 넣었습니다(운영진이 로그인할 때 쓰는 세 단어 문구를 만드는 데 씁니다). `hz-server`에 포함됩니다. | CC BY 3.0 US (<https://creativecommons.org/licenses/by/3.0/us/>), 원본 <https://www.eff.org/dice>. 파일 옆의 [`staff_words.LICENSE.md`](./crates/hz-core/src/staff_words.LICENSE.md)에도 적었습니다. 이 단어 목록에는 코드의 AGPL이 아니라 CC BY 3.0 US가 적용됩니다. |
