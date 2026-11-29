# 46Hz 로고

유한회사 사십육헤르쯔의 로고예요(대표가 2026-11-18에 정했어요). 그림 파일은 AGPL대로 복사하고 고칠 수 있지만, 상표로 쓰는 규칙은
[`TRADEMARK.md`](../../TRADEMARK.md)를 따라요. 여러분의 소프트웨어나 서비스가 유한회사 사십육헤르쯔의 것이거나 그 승인을 받은 것처럼
보이게 쓰면 안 돼요.

모든 파일은 `scripts/brand.ts`가 그려요(`npm run brand`). 파일을 직접 고치지 말고
스크립트를 고쳐 주세요. `npm run test:scripts`가 어긋난 파일을 잡아요.

## 회사 로고

물결 두 줄(목소리와 그 메아리)과 "46Hz" 로고타입이에요. H의 가로획도 물결 한 주기예요.

| 파일 | 쓰는 곳 |
| :-- | :-- |
| `company-logo.svg`, `company-logo-on-dark.svg` | 심벌과 로고타입을 나란히 (밝은 바탕, 어두운 바탕) |
| `company-symbol.svg`, `company-symbol-on-dark.svg` | 물결 심벌만 |
| `company-symbol-mono.svg` | 한 가지 색 (도장, 단색 인쇄) |
| `company-icon.svg` | 회사 심벌을 타일 위에 |
| `logotype.svg`, `logotype-on-dark.svg` | 로고타입만 |

## 앱 로고

우편함이에요. 흰 편지를 물결 두 줄이 가르고, 덮개 끝 바로 위에 점이 하나 뚫려 있어요(바탕이 비쳐요). 타일은 맑은 하늘에서 깊은 세이지로
내려가요.

| 파일 | 쓰는 곳 |
| :-- | :-- |
| `app-icon.svg` | 앱 아이콘, 48px 이상 |
| `app-icon-small.svg` | 20~40px (물결 한 줄, 조금 큰 점: 두 줄은 작으면 뭉개져요) |
| `app-icon-16.svg` | 16px (점이 픽셀 두 칸에 맞아요) |
| `app-logo.svg`, `app-logo-on-dark.svg` | 앱 심벌과 로고타입을 나란히 |
| `app-mark.svg`, `app-mark-on-dark.svg` | 타일 없는 심벌 (밝은 바탕, 어두운 바탕) |
| `app-mark-mono.svg` | 한 가지 색 |

## 색

| 이름 | 색 |
| :-- | :-- |
| 타일 (위→아래) | `#7CC8F2` → `#3FAEAE` → `#27786B` |
| 선, 밝은 바탕 (왼→오) | `#22776B` → `#35A3A6` → `#5AB8E6` |
| 선, 어두운 바탕 | `#3DBBA5` → `#6CCBD6` → `#9AD8F7` |
| 글자 | `#222834` (어두운 바탕 `#E7ECF3`) |

## 규칙

- SVG에는 경로, 사용자 좌표 그라데이션, 불투명도만 써요. 점은 그리지 않고 편지에서 뚫어요(`fill-rule="evenodd"`). 글꼴, 필터, 마스크, 스타일은 쓰지 않아요.
- 작은 크기에서는 크기에 맞는 그림을 써요(위 표).
