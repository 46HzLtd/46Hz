# 46Hz 느린 편지함 (46Hz Letterbox)

한국어 | [简体中文](README.zh-CN.md)

**이름 없이 털어놓는 고민 편지, 답장은 다른 사람이 써요.**

[![CI](https://github.com/46HzLtd/46Hz/actions/workflows/ci.yml/badge.svg)](https://github.com/46HzLtd/46Hz/actions/workflows/ci.yml)
[![License: AGPL-3.0-or-later](https://img.shields.io/badge/license-AGPL--3.0--or--later-blue.svg)](LICENSE)

## 무엇인가

46Hz는 계정 없이 쓰는 익명 편지함 소프트웨어예요. 이름은 슈만 공명의 7차 모드(약 45.9Hz)에서 따왔어요.

- **계정이 없어요**: 기기 세션과 편지함 열쇠(`46HZ-XXXX-XXXX`)만으로 써요. 이메일도 비밀번호도 받지 않아요.
- **전하기 전에 살펴요**: 편지·답장·구절 댓글은 접수 즉시 원문을 봉인하고, 오프라인 규칙과 선택적 로컬 PII 모델로 개인정보를 가린 뒤에만 운영진과 외부 AI가 살펴요. 운영진(모더레이터)이 검토해서 승인한 편지와 답장만 전해져요.
- **천천히 전해요**: 편지는 지연 배달을 거쳐 다른 사람에게 보이고, 답장을 쓰기로 한 사람은 15분 리스 안에서 써요.
- **AI가 없으면 사람이 봐요**: AI 공급자를 설정하지 않았거나 호출에 실패하면 추측하지 않고 모든 편지와 답장을 `SENSITIVE`로 보류해 사람이 검토해요. 로컬 PII 모델이 응답하지 않을 때는 외부 AI를 전혀 부르지 않고 암호화 대기열에 보관해요. 오프라인 PII 스크러버와 위기 스캐너는 언제나 동작해요.
- **나이에 따라 달라요**: 14세 미만에게는 편지함 대신 지원 안내를 보여 줘요. 스스로 14~17세라고 고른 사람의 편지는 상담 화면의 운영진(관리자·모더레이터)만 답장하고, 이 사람들은 동료의 편지에 답장하지 않아요.
- **언어와 운영**: 번역을 켜면 한·영·중 번역문과 원문을 함께 확인할 수 있어요. 운영진은 [내용 없는 실적표](docs/operations/staff.md)를 내려받을 수 있어요.
- **읽을 수 있는 개인정보를 남기지 않으려 해요**: 편지함을 처음 만들 때 민감정보 처리에 따로 동의를 받아요. 편지·답장·구절 댓글의 원문과 법령이 요구하는 접속 기록은 접수 시점에 대표의 오프라인 순수 양자 내성 열쇠로 봉인해서 서버도 운영진도 열 수 없어요.
- **이런 것은 아니에요**: 의료 서비스, 진단 도구, 실시간 위기 상담 채팅이 아니에요. 위기 지원 안내는 한국과 중국 대륙 번호만 제공해요.

## 빠른 시작

Rust stable 1.88 이상, Node.js 24 또는 26 이상, npm이 필요해요. Linux, macOS, Windows(x86_64 · Arm64)에서 개발할 수 있어요. Windows에서는 Rust가 쓸 C 툴체인으로 llvm-mingw가 하나 더 필요해요(Visual Studio는 필요 없어요).

```bash
npm ci
npm run dev
```

브라우저에서 `http://localhost:3000/`을 열어요.

도구 전체 목록, 플랫폼별 준비, 개발용 운영진 계정, 검증 게이트는 [개발 환경과 검증](docs/development.md)에 있어요.

## 구조

모든 데이터와 비즈니스 로직은 Rust가 맡아요. 웹과 네이티브 앱은 `hz-server`의 REST + SSE API(`/api/v1/*`)만 불러요.

| 경로 | 역할 |
| :--- | :--- |
| `crates/hz-core` | 도메인 모델, 설정, 자격 증명, 리스 규칙 |
| `crates/hz-storage` | 저장소(내장 SQLite WAL · PostgreSQL)와 마이그레이션 |
| `crates/hz-ai` | 외부 AI 공급자 전송, 선택적 1단계 로컬 PII 모델, 오프라인 PII 스크러버와 위기 스캐너 |
| `crates/hz-scheduler` | 지연 배달, 리스 만료, 대기 중인 로컬 가림 처리, 기한이 지난 기록 정리 |
| `crates/hz-server` | REST + SSE API 서버, 운영진 인증, 선택형 내장 웹 UI |
| `crates/hz-indexer` | 네이티브 앱용 서명 서버 디렉터리 |
| `crates/hz-platform` | OS 연동(비공개 파일, 로그, Windows 서비스) |
| `crates/hz-seal` · `crates/hz-unseal` | 출처·원문 봉인을 쓰는 쪽 · 오프라인 열쇠 PC에서 여는 쪽 |
| `apps/web` | Next.js 웹 앱(순수 프런트엔드) |
| `apps/native` | Android(.NET MAUI)와 Windows(WinUI 3) 앱, 서버 관리 앱, 열쇠 PC 앱 |
| `shared/` | 로캘, 디자인 토큰, OpenAPI 계약 |

자세한 내용은 [구조](docs/architecture.md)에 있어요.

## 문서

| 문서 | 내용 |
| :--- | :--- |
| [개발 환경과 검증](docs/development.md) | 플랫폼별 준비(x86_64 · Arm64), 개발 서버, 개발용 계정, 검증 게이트, CI |
| [구조](docs/architecture.md) | 크레이트와 앱이 맡은 일 |
| [설정과 환경 변수](docs/operations/configuration.md) | 설정이 오는 곳, 운영에 필요한 환경 변수, 서비스 이름, 소스 코드 링크 |
| [운영진 계정과 세 단어 로그인](docs/operations/staff.md) | 첫 관리자, 세 단어 로그인과 자체 교체, 역할 |
| [출처 봉인과 열쇠 PC](docs/operations/origin-seal.md) | 봉인 열쇠, 원문·출처 봉인, 보관 등급, 열쇠 PC 앱과 키트 |
| [안전 검토](docs/operations/safety.md) | 로컬 개인정보 가림, 답장 자동 검사, 위기 알림, 14~17세 상담가 답장 |
| [기록과 개인정보](docs/operations/compliance.md) | 운영진 접속 기록, 수사기관 요청, 가입 동의와 내 기록, 개인정보 처리방침 |
| [Docker와 Compose](docs/operations/docker.md) | 컨테이너로 띄우기, 백업, 옮겨 오기 |
| [Windows 서버 운영](docs/operations/windows.md) | Windows 서비스, 서버 관리 앱, 서버 관리 명령 |
| [백업, 업그레이드, 데이터베이스 이전](docs/operations/maintenance.md) | 백업, 운영 점검, 판 올리기, PostgreSQL로 옮기기 |
| [재현 가능한 빌드와 출처 증명](docs/operations/reproducible-builds.md) | 4자리 빌드 버전, 비트 단위 재현 검증, SLSA 출처 증명 |

그 밖의 문서예요.

- [`shared/README.md`](shared/README.md): 계약, 로캘, 디자인 토큰
- [`scripts/wsl/README.md`](scripts/wsl/README.md): WSL2에서 하는 Linux 빌드
- [`AGENTS.md`](AGENTS.md): 에이전트와 기여자가 지킬 규칙

## 기여와 제보

- **기여**: 누구나 기여할 수 있어요. 방법과 지킬 점은 [`CONTRIBUTING.md`](CONTRIBUTING.md)에 있어요.
- **이슈**: 버그, 빌드와 설치 문제, 기술 제안과 질문처럼 기술에 관한 이슈를 받아요. 이슈는 누구나 볼 수 있으니 고민이나 개인적인 이야기는 적지 말아 주세요. 지금 힘든 일이 있다면 가까운 응급 서비스나 지원 기관에 연락해 주세요(<https://zetin.46hz.kr/support-resources>).
- **보안 취약점**: 공개 이슈로 올리지 말고 [`SECURITY.md`](SECURITY.md)에 적힌 방법으로 비공개로 알려 주세요.
- **이름과 로고**: 쓰는 규칙은 [`TRADEMARK.md`](TRADEMARK.md)에 있어요. 이 코드의 기본 이름은 "46Hz"이고, 서비스를 운영할 때는 여러분의 이름을 정해요([서비스 이름](docs/operations/configuration.md#서비스-이름)).
- **소스 코드 링크**: 고친 판으로 서비스를 운영한다면 이용자가 그 판의 소스를 받을 수 있어야 해요(AGPL 13조, [소스 코드 링크](docs/operations/configuration.md#소스-코드-링크)).

## 라이선스

Copyright (C) 2026 46Hz authors

46Hz 핵심 소프트웨어는 **AGPL-3.0-or-later** 라이선스([`LICENSE`](LICENSE))로 배포돼요. 이 라이선스는 이름과 로고를 상표로 쓸 권리를 주지 않아요([`TRADEMARK.md`](TRADEMARK.md)). 직접 의존성 라이브러리, 번들 글꼴(나눔스퀘어라운드, 마루 부리, Resource Han Rounded SC), 아이콘(Material Symbols Rounded), 그리고 운영진 세 단어 로그인 문구 생성에 사용한 EFF Large Wordlist(CC BY 3.0 US, [`crates/hz-core/src/staff_words.txt`](crates/hz-core/src/staff_words.txt))의 저작권과 라이선스 고지는 [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)에서 확인할 수 있어요.
