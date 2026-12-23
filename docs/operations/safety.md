# 안전 검토

편지를 승인하는 규칙, 답장을 자동으로 살피는 방법, 위기 알림, 14~17세의 편지에 상담가가 답장하는 흐름을 적었어요.

[문서 안내로 돌아가기](../../README.md#문서)

## 편지 검토

- **승인과 위험도**
  - 답장할 사람에게는 `APPROVED`이면서 위험도가 `NORMAL`인 편지만 보여요.
  - AI가 없으면 모든 편지가 `SENSITIVE`로 기다려요. 검토 화면에서 승인을 고르면 위험도도 `NORMAL`로 함께 바뀌어요.
  - `HIGH`나 `BLOCKED`인 편지는 저절로 낮아지지 않아요. 모더레이터가 `NORMAL`을 직접 골라야 승인돼요.
  - 다른 위험도로 승인하면 서버가 `422`(`riskLevel: required`)로 거절해요. 오탐 복구(`RESTORE_FALSE_POSITIVE`)도 같아요.
  - 이미 승인한 편지의 위험도를 올려 답장할 사람에게서 거두는 것은 그대로 할 수 있어요.
  - 상담 풀의 편지는 위험도와 상관없이 운영진이 답하므로 이 규칙을 받지 않아요.
- **먼저 볼 편지**
  - 목록은 기본으로 확인이 필요한 순(`sort=attention`)이에요. 아직 아무도 결정하지 않은 `HIGH`·`BLOCKED` 편지, 그 밖의 `PENDING` 편지, 이미 결정한 편지 순서예요. 앞의 두 묶음은 오래 기다린 편지가 위에 와요.
  - 결정은 저장할 때 남아요. 상태와 위험도를 바꾸지 않고 저장해도 확인한 편지가 돼요.
  - `?filter=unreviewed`는 아직 아무도 결정하지 않은 위기 편지만, `?filter=withheld`는 승인했지만 답장할 사람에게 보이지 않는 편지만 보여 줘요.
  - 대시보드는 두 건수를 따로 보여 줘요(동료 풀만 세요).

## 답장 자동 검사와 위기 알림

- **답장 자동 검사**
  - 답장(`POST /api/v1/replies`)은 리스를 가진 사람의 것만 받고(리스가 없으면 AI를 부르지 않아요), 쓴 글과 전해질 글을 모두 오프라인 위기 사전으로 살펴요.
  - 위기 상담전화나 지원 기관의 이름과 번호를 알려 주는 것만으로는 위기 신호로 보지 않아요.
  - 편지·답장·구절 댓글은 접수 즉시 원문을 `46hz-raw-v1`로 봉인하고, 오프라인 규칙과 선택적 로컬 PII 모델(`HZ_AI_PII_*`, 운영 환경에서는 루프백 전용)로 개인정보를 가린 글만 저장하고 검토 화면에 보여 줘요(답장에 적힌 위기 상담전화 번호는 그대로 둬요).
  - 로컬 PII 모델이 잠시 응답하지 않으면 외부 AI를 전혀 부르지 않고, 작성된 본문은 `HZ_PENDING_TEXT_KEY`(32바이트 AES-256-GCM, 운영 환경에서 `HZ_AI_PII_ENABLED=true`이면 필수, `hz-server config generate-secret HZ_PENDING_TEXT_KEY`로 생성)로 암호화해 `mask_state = PENDING` 상태로 대기열에 보관해요.
    - 대기 중인 글은 운영진 검토 목록·상담가 대기열·동료 답장함에 나타나지 않고, 작성자에게는 "가리는 중" 안내만 보여요.
    - 백그라운드 드레인 워커가 로컬 PII 모델이 돌아오면 오래된 순으로 자동 복호화·가림·위험도 분류를 마치고 `pending_text`를 비워 `FULL`로 전환해요.
    - 대기 건수가 0보다 크면 `/admin` 대시보드와 `hz-server origin stats`(서버 매니저 개요 경고 포함)에 건수만 표시해요.
  - AI를 켠 서버는 개인정보를 가린 글만 외부 AI로 보내 위험도를 분류하고 둘 중 높은 쪽을 따르며, AI가 없거나 실패하거나 로컬 PII 모델이 실패하면 외부 AI를 부르지 않고 `SENSITIVE`로 보류해요.
  - 사람마다 제출 수 제한(`writeLetter` 한도)이 걸려요.
- **위험도별 처리**
  - `NORMAL`·`SENSITIVE`는 지금처럼 모더레이터의 승인을 기다려요.
  - `HIGH`는 보류되어 모더레이터가 더 낮은 위험도(`NORMAL`·`SENSITIVE`)를 지정해 승인할 때만 전해지고, `BLOCKED`는 바로 거절되어 다시 승인할 수 없어요.
  - 두 경우 모두 쓴 사람에게 지원 안내(EXIT)를 보여 주고(응답의 `routedToSupport`), 운영진에게 `moderation.alert`를 보내며, 그 답장의 출처 기록을 `TROUBLING`으로 올려요.
  - 이 자동 승격만으로는 편지를 쓴 사람이 편지를 지울 때 봉인 사본이 남지 않아요.
  - 모더레이터가 그 답장을 거절하거나, 편지를 쓴 사람이 신고하거나, 답장 쓴 사람이 이용 정지되면 그때부터 예전처럼 편지에도 셈해요.
  - 모더레이터가 답장에 지정하는 위험도는 `NORMAL`·`SENSITIVE`뿐이고(그 밖은 `422 riskLevel: invalid`), 거절할 때는 검사가 매긴 위험도가 그대로 남아요.
  - 관리자 답장 목록은 위험도(`?risk=`)로 거를 수 있고, 기본으로 `HIGH`로 보류된 답장, 그 밖의 대기 중인 답장 순서예요.
  - 답장의 위험도는 `replies.risk_level` 열에 남아요.
- **막는 곳은 서버예요**: 응답의 `routedToSupport`를 모르는 클라이언트를 써도 서버에서 똑같이 보류·거절되고 운영진 알림도 가요.
- **위기 알림(콘솔 화면)**
  - `moderation.alert`가 오면 운영 콘솔의 모든 화면 위쪽에 종류, 위험도, 시각과 검토 화면으로 가는 링크가 나타나요. 스위치와 상관없어요.
  - 그 편지나 답장을 열거나 알림을 닫을 때까지 남고, 로그아웃하면 사라져요.
  - 열려 있는 탭의 메모리에만 있어서, 탭을 새로 열기 전에 온 위기 편지는 목록과 대시보드의 건수로 확인해요.
- **위기 알림(브라우저)**
  - `/admin/account`의 알림 스위치를 켜면, 위기(`HIGH`)나 위협(`BLOCKED`)으로 걸린 편지·답장의 `moderation.alert`를 브라우저 알림으로 띄워요.
  - 알림 권한은 스위치를 누를 때만 묻고, 켠 상태는 그 브라우저에만 기억해요.
  - 알림에는 글 내용 없이 종류와 위험도만 담기고, 누르면 그 편지나 답장의 검토 화면이 열려요.
  - 상담가가 켜면 새로 들어온 14~17세의 편지(`counsel.letter`)를 같은 방식으로 알려 주고, 누르면 상담가 화면의 그 편지가 열려요.
  - 관리자 탭이 열려 있을 때만(뒤에 있어도) 오며, 서버는 메일이나 푸시를 보내지 않고 서비스 워커도 없어요.

## 14~17세 상담가 답장

- **누가 해당하나요**
  - 편지함을 만들 때 나이 범위에서 "14~17세"(`UNDER_18`)를 고른 사람이에요.
  - 나이 범위는 그 뒤에 바꿀 수 없어요(바꾸는 화면도 API도 아직 없어요).
  - 프로필(`GET /api/v1/session/me` 등)의 `counselorOnly`가 `true`이고, 공개 설정(`GET /api/v1/config/public`)의 `counselorPool: true`가 이 기능이 있는 서버라는 표시예요.
- **편지**
  - 확정한 편지는 상담가 풀(`letters.pool = COUNSELOR`)로 가요.
  - 안전 검사는 그대로라서 `NORMAL`·`SENSITIVE`는 `PENDING`, `HIGH`는 `ROUTED_TO_SUPPORT`(지원 안내와 `moderation.alert`), `BLOCKED`는 `REJECTED`예요.
  - 이 편지는 동료 답장함, 답장 리스, `letter.available` 알림에 절대 나오지 않고, 어른이 리스를 잡으려 하면 `409 INELIGIBLE_LETTER`예요.
  - 공명 확장도 없어요(`canExpand: false`, `POST /letters/{id}/expand`는 `409`).
- **동료 답장 막기**
  - 이 사람에게 `GET /api/v1/reply-pool`은 빈 목록과 `counselorOnly: true`를 주고, 리스 잡기·답장 맥락·답장 코치·답장 제출은 레이트 리밋·저장소·AI보다 먼저 `403 MINOR_PEER_REPLY`로 거절해요.
  - 이 코드를 모르는 클라이언트도 응답의 `message`에 담긴 그 사람 언어의 안내를 보여 줘요(진짜 막는 곳은 서버예요).
- **상담 화면**: 운영진(MODERATOR와 ADMIN)은 `/admin/counsel`에서 대기열을 보고 답장해요. 모든 호출은 스태프 접속 기록에 남아요.
  - `GET /api/v1/admin/counsel/letters?state=unanswered|answered|all`: 기본은 아직 운영진이 답하지 않은 편지. `PENDING`·`APPROVED`·`ROUTED_TO_SUPPORT`인 상담 풀 편지를 `HIGH` 먼저, 그다음 오래된 순으로 최대 200통, 가린 본문의 앞 160자만 보여 줘요.
  - `GET /api/v1/admin/counsel/letters/{id}`: 개인정보를 가린 본문과 운영진 답장만 보여 줘요. 원문, 쓴 사람의 별칭·신뢰 점수·출처 기록, 그 사람의 다른 편지는 보여 주지 않아요. 동료 풀 편지는 `404`예요.
  - `POST /api/v1/admin/counsel/replies` (`{letterId, text}`, 20~3000자): 운영진 한 사람은 편지 하나에 한 번만 답장해요(`409 ALREADY_REPLIED`).
    - 운영진이 쓴 글이라 코치·자동 검사·가리기 없이 `APPROVED`로 저장되고 `deliveryDelaySeconds`가 지나면 편지함에 전해지며, `PENDING`이던 편지는 `APPROVED`가 돼요.
    - 다른 답장처럼 봉인된 출처 기록 하나와 `COUNSELOR_REPLIED` 검토 기록이 같은 트랜잭션에 남아요.
- **받는 쪽**
  - 14~17세 이용자는 편지함에서 운영진의 답장을 "운영진 답장"(`fromCounselor: true`)으로 받아요.
  - 운영진이 답장을 쓰려면 `users` 행이 필요해서 첫 답장 때 전용 행(`users.kind = COUNSELOR`)을 만들어 계정에 이어요.
  - 이 행은 세션이 없고, 이용자 수·`/admin/users`·편지함 만료 정리·신뢰 점수 어디에도 들어가지 않아요.
- **운영진이 보는 것**
  - 운영진(ADMIN과 MODERATOR)에게 새 14~17세 편지가 `counsel.letter`(`letterId`, `riskLevel`, 시각만) SSE로 가요.
  - 검토 화면의 편지 목록은 기본으로 동료 풀만 보여 주고 `?pool=COUNSELOR`로 상담 풀을 따로 볼 수 있어요(상태별 건수도 고른 풀만 세요).
  - 대시보드의 대기 건수는 동료 풀만 세고, 따로 `counselorQueue`(답장을 기다리는 14~17세 편지)와 `activeCounselors`(활동 중인 ADMIN·MODERATOR 계정 수)를 보여 줘요.
  - 관리자 답장 목록(`GET /admin/replies`)은 풀로 거르지 않아서 상담 답장도 함께 보여요.
  - MCP의 공명 현황은 동료 풀만 세요.
- **저장하는 곳**
  - `staff_accounts.role`은 `ADMIN`과 `MODERATOR`를 받고, `moderation_events.actor_role`은 이전 감사 기록 호환을 위해 `COUNSELOR`도 계속 받아요.
  - 상담 답장 계정 연결과 풀은 `staff_accounts.counselor_user_id`, `users.kind`, `letters.pool` 열에 남아요.
