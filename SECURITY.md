# 보안 정책 (Security Policy)

## 취약점 알리기

보안 취약점은 **공개 이슈나 풀 리퀘스트로 올리지 말아 주세요.** 고쳐지기 전에 알려지면 편지를 쓰는 사람들이 위험해질
수 있어요. 아래 둘 중 편한 방법으로 비공개로 알려 주세요.

- GitHub의 비공개 취약점 제보: 이 저장소의 **Security** 탭에서 **Report a vulnerability**
  (<https://github.com/46HzLtd/46Hz/security/advisories/new>)
- 이메일: <official@46hz.co.kr>

다음을 적어 주시면 빨리 확인할 수 있어요.

- 영향을 받는 부분(서버, 웹, 앱, 배포 구성)과 버전 또는 커밋
- 다시 일으키는 방법
- 예상되는 영향

## 답하는 방식

- 작은 회사가 운영해서 답이 늦을 수 있어요. 확인하는 대로 알려 드려요.
- 고친 뒤에는 원하시면 알려 주신 분의 이름을 밝혀 감사드려요.
- 포상금 제도는 없어요.

## 조사할 때 지켜 주세요

- 운영 중인 서비스(`zetin.46hz.kr` 등)에서 다른 사람의 편지나 데이터에 접근하지 말아 주세요. 서비스를 느리게 하거나
  멈추게 하는 시험도 하지 말아 주세요.
- 시험은 직접 띄운 서버에서 해 주세요([README.md](README.md)의 "빠른 시작").
- 알아낸 내용은 고쳐질 때까지 공개하지 말아 주세요.

## 지원하는 버전

보안 수정은 `main`에 넣고 다음 릴리스에 담아요. 지난 릴리스를 따로 고쳐서 다시 내지는 않아요.

---

## In English

Please do not report a vulnerability in a public issue or pull request. Report it privately instead:

- GitHub private vulnerability reporting: **Security** tab, **Report a vulnerability**
  (<https://github.com/46HzLtd/46Hz/security/advisories/new>)
- E-mail: <official@46hz.co.kr>

Tell us the affected part (server, web, apps, deployment) and its version or commit, how to reproduce it, and the
impact you expect. A small company runs this project, so a reply can take a while; we will tell you once we have
checked your report. After a fix we thank the reporter by name if they wish. There is no bounty. Do not access other
people's letters or data on a running service such as `zetin.46hz.kr`, and do not degrade it: test on your own
server ([README.md](README.md)). Please keep what you find private until it is fixed. Fixes land on `main` and ship
in the next release; earlier releases are not patched separately.
