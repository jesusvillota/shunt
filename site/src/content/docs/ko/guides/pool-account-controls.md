---
title: 풀 계정 제어
description: 개별 풀 계정을 일시 정지하고, 사용 가능한 계정을 가장 빨리 리셋되는 순서로 정렬하기 — 둘 다 관리자 대시보드에서 런타임에, 설정 변경이나 재시작 없이.
---

계정 풀 선택([Anthropic 멀티 계정](/ko/guides/anthropic-multi-account/), [Codex 멀티 계정](/ko/guides/codex-multi-account/)) 위에는 두 가지 런타임 제어가 있습니다: 단일 계정 일시 정지, 그리고 사용 가능한 계정을 번-레이트 헤드룸 대신 가장 빨리 쿼터가 리셋되는 순서로 정렬하는 것입니다. 두 기능 모두 관리자 대시보드의 "Managed pool health" 표에서, 또는 관리자 API를 직접 호출해서 조작합니다. 둘 다 메모리 전용입니다 — 재시작하면 초기화되므로 `shunt.toml`은 전혀 건드리지 않습니다.

## 계정 일시 정지

일시 정지는 설정 쪽의 `disabled = true`와 마찬가지로 계정을 선택 대상에서 제외하지만, `shunt.toml`을 편집하거나 계정을 로그아웃시키지 않습니다. 자격 증명과 쿼터 이력은 그대로 유지되며, 일시 정지된 계정은 재개될 때까지 단순히 선택 후보로 나타나지 않습니다.

`disabled`와는 다릅니다:

| | `disabled` (설정) | `paused` (런타임) |
| :-- | :-- | :-- |
| 설정 방법 | `shunt.toml`, 리로드 필요 | 관리자 대시보드 또는 `PATCH /admin/api/pool/{provider}/accounts/{account_ref}` |
| 재시작 후 유지 | 예 | 아니오 |
| 사용 사례 | 다시 시작할 때까지 계정에 대한 모든 호출 중지 | 설정 왕복 없이 잠시 계정을 빼두는 임시 운영 개입 |

대시보드에서: **Manage pool accounts → Managed pool health**를 열고 해당 계정 행의 **Pause**를 클릭합니다. 상태가 `paused`로 표시되며, **Resume**을 클릭하면 다시 복귀합니다. 두 버튼 모두 write 등급 관리자 세션이 필요합니다.

API를 직접 호출하는 경우 (write 등급 자격 증명 필요):

`account_ref`는 `GET /admin/api/pool`의 각 account 객체가 반환하는 불투명 식별자입니다. 표시 이름 `name` 대신 이 값을 사용하므로 같은 이름의 서로 다른 계정도 개별적으로 제어할 수 있습니다.

```bash
curl -X PATCH "$SHUNT_URL/admin/api/pool/anthropic/accounts/$ACCOUNT_REF" \
  -H "x-shunt-admin-token: $ADMIN_TOKEN" \
  -H "content-type: application/json" \
  -d '{"paused": true}'
```

재개하려면 `"paused": false`로 설정하세요. 전체 엔드포인트 참조는 [`PATCH /admin/api/pool/{provider}/accounts/{account_ref}`](/ko/reference/endpoints/)를 참고하세요.

## 계정 중지

프로바이더가 해당 계정에서 아무것도 받지 않아야 할 때 계정을 중지합니다. 중지된 계정(`disabled = true`)은 선택되지 않으며, shunt는 사용량 조회, 윈도 프라이밍, 토큰 갱신, 프로젝트 검색, 프로브, 플랜 조회 같은 백그라운드 호출도 하지 않습니다. 관리자 로그인 및 갱신 경로는 `409`를 반환합니다. 설정은 `shunt.toml`에 저장되므로 재시작 후에도 유지됩니다.

```bash
echo '{"disabled":true}' | shunt admin PATCH /providers/antigravity/accounts/work --body-stdin
```

다시 시작하려면 `{"disabled":false}`를 보냅니다. 로그인 저장소를 공유하는 프로바이더(같은 `auth`)도 이름이 같은 계정을 중지된 것으로 처리합니다. 게이트웨이가 파일을 다시 읽으면(보통 1초 이내) 적용되며, 이미 진행 중인 요청이나 조회는 끝까지 실행됩니다. 수동 명령인 `shunt login`은 차단되지 않습니다. 프로바이더에 계정 목록이 없었다면 중지할 때 모든 계정이 목록에 기록되므로, 이후에 로그인한 계정은 목록에 추가해야 합니다.

`shunt pool --json`에서 `disabled`는 중지, `tos_blocked`는 Google의 차단, `paused`는 런타임 일시 정지를 뜻하며 서로 독립적입니다.

## 가장 빨리 리셋되는 순서로 정렬하기

`[server.pool] sort_by_reset`(기본값 `false`)은 *available* 계층의 정렬 방식을 바꿉니다: 가장 큰 예상 번-레이트 헤드룸 대신, 계정을 알려진 쿼터 리셋 시각이 가장 이른 순서(오름차순 — 가장 먼저 회복되는 계정을 먼저 시도하고, 리셋 신호가 없는 계정은 맨 뒤로 정렬)로 정렬합니다. 아이디어는 가장 먼저 보충될 계정을 먼저 소진시켜, 리셋이 늦은 계정은 예비로 남겨두는 것입니다.

`[server.pool]`은 — 따라서 이 설정도 — 프로바이더별이 아니라 프로세스 전체에 적용되므로, 이를 토글하면 풀링된 모든 프로바이더에 동시에 영향을 줍니다.

`shunt.toml`에서 설정:

```toml
[server.pool]
sort_by_reset = true
```

또는 풀 표 위의 대시보드 체크박스("Rank available accounts by soonest quota reset instead of burn-rate headroom")로 런타임에 토글하거나, 직접 호출:

```bash
curl -X PATCH "$SHUNT_URL/admin/api/pool" \
  -H "x-shunt-admin-token: $ADMIN_TOKEN" \
  -H "content-type: application/json" \
  -d '{"sort_by_reset": true}'
```

런타임 토글은 해제되거나 프로세스가 재시작될 때까지 설정 파일의 값을 덮어쓰며, 그 이후에는 다시 설정 파일의 값이 적용됩니다. 재시작 없이 명시적으로 오버라이드를 해제하려면 `null`을 보내세요:

```bash
curl -X PATCH "$SHUNT_URL/admin/api/pool" \
  -H "x-shunt-admin-token: $ADMIN_TOKEN" \
  -H "content-type: application/json" \
  -d '{"sort_by_reset": null}'
```

필드를 아예 생략하면 아무 효과가 없습니다 — 현재 오버라이드(또는 그 부재)를 그대로 둡니다; 명시적인 `null`만이 해제합니다.

`GET /admin/api/pool`은 유효한 값(오버라이드 또는 설정값)을 최상위 `sort_by_reset` 불리언으로 보고합니다. `[server.pool]` 자체가 없으면 이 설정은 전혀 효과가 없습니다 — 이 설정이 바꾸려는 레거시 선택 경로 자체가 실행되지 않기 때문입니다 — 따라서 `[server.pool]`이 존재하기 전까지는 런타임 토글과 `GET /admin/api/pool`이 보고하는 값 모두 아무 의미가 없습니다.

## 주간 리셋이 가장 빠른 순서로 정렬하기

`[server.pool] sort_by_weekly_reset`(기본값 `false`)은 그 정렬을 주간 윈도우로 좁힙니다: 모든 윈도우 중 가장 이른 리셋이 아니라, 사용 가능한 계정을 관리 주간 리셋(`7d`, Fable 모델은 `7d_oi`) 기준 오름차순으로 정렬합니다 — 주간 한도가 가장 먼저 보충되는 계정을 먼저 시도하고, 주간 리셋 신호가 없는 계정은 맨 뒤로 정렬합니다. 주간 리필이 가장 임박한 계정부터 소진시키고 나머지는 남겨두려는 것입니다. 두 플래그가 모두 설정되면 주간 리셋 순서가 우선합니다.

`shunt.toml`에서 설정:

```toml
[server.pool]
sort_by_weekly_reset = true
```

또는 직접 런타임에 토글:

```bash
curl -X PATCH "$SHUNT_URL/admin/api/pool" \
  -H "x-shunt-admin-token: $ADMIN_TOKEN" \
  -H "content-type: application/json" \
  -d '{"sort_by_weekly_reset": true}'
```

`sort_by_reset`과 마찬가지로, 런타임 토글은 해제되거나 프로세스가 재시작될 때까지 설정 파일의 값을 덮어쓰며, 명시적으로 해제하려면 `null`을 보내고 필드를 생략하면 아무 효과가 없습니다. 바디에 `"provider": "<name>"`을 추가하면 해당 공급자에게만 덮어쓰기가 적용되며, 이는 프로세스 전체 값보다 우선합니다. 알 수 없는 공급자 이름은 `404`를 반환하며 아무것도 변경하지 않습니다. `GET /admin/api/pool`은 유효한 값을 최상위 `sort_by_weekly_reset` 불리언(및 각 공급자 객체의 값)으로 보고하며, `[server.pool]` 자체가 없으면 이 설정 역시 전혀 효과가 없습니다.

## 사용자 지정 순위

사용자 지정 순서는 새 대화에 적용되는 엄격한 폭포식 순서로, `shunt.toml`의 각 계정 `priority`(`1`이 먼저)입니다. `PUT`은 프로바이더의 모든 계정을 한 번씩 나열한 순서를 저장하고, `DELETE`는 우선순위를 제거해 균형 선택으로 돌아갑니다.

```bash
echo '{"order":["work","home"]}' | shunt admin PUT /providers/anthropic/ranking --body-stdin
shunt admin DELETE /providers/anthropic/ranking
```

## `goal`과 `/delegate-cli`가 사용할 모델 고르기

`shunt model-prefs`는 codex, opencode, agy 모델을 켜거나 끕니다. 필터가 켜져 있는 동안 `goal` 도구와 `/delegate-cli`는 켜진 모델만 보며(`shunt models --json`으로 읽음), `goal`은 꺼진 모델을 지정한 경로를 거부합니다. 기본값으로 각 모델 계열의 최신 버전이 켜집니다. 선택은 `~/.shunt/models.json`에 저장됩니다. Codex 모델을 전환하면 `shunt sync-routes`도 실행됩니다.

```bash
shunt model-prefs show
shunt model-prefs set codex gpt-6.1-sol off
shunt model-prefs filter on
shunt model-prefs ranker codex --model gpt-6-sol --effort high
shunt model-prefs rerank
```

`show`는 이 머신의 `~/.local/share/opencode/log/opencode.log`에서 읽은 각 OpenCode 무료 모델의 상태(`reachable`, `rate limited`, `unknown`)도 알려 줍니다.

`ranker`는 OpenCode 모델의 순위를 매길 플랫폼, 모델, 추론 노력 수준을 고르며(기본값 `claude`), `~/.shunt/models.json`의 `ranker` 키에 저장합니다. `ranker-models <platform>`은 선택지를 나열합니다. Claude와 AGY는 `--model`, `--effort`를, Codex는 `-m`과 `-c 'model_reasoning_effort="high"'`를 전달하며, OpenCode는 모델만 받습니다. `chatgptweb`은 shunt가 브라우저 세션을 시작할 수 없어 거부됩니다.

OpenCode 순위 에이전트는 가장 좋은 모델부터 나열한 순서 하나를 반환합니다: `{"order": ["opencode/<id>", ...]}`. 프롬프트에는 현재 모델 ID와 `~/.shunt/opencode-rank-criteria.md`의 원문이 포함됩니다. 이 파일에는 자유로운 일반 텍스트를 쓸 수 있습니다. 기본 기준은 실제 저장소에서의 에이전트 코딩입니다: 코드 읽기, 파일 수정, 도구와 테스트 실행, 지시 준수. 최신 벤치마크, 특히 에이전트 코딩 벤치마크도 찾도록 요청합니다. Shunt는 알 수 없는 ID와 중복을 제거하고 빠진 현재 ID를 목록 순서대로 끝에 추가합니다. `shunt models opencode --json`은 `rank`를 포함하며, `opencode_rank`는 `ranked_at`과 `order`만 저장합니다. 이전 `scores` 데이터는 읽을 때 무시하고 다음 저장 때 제거합니다. 잘못된 JSON, 시간 초과, `order` 배열 누락 시 이전 순위를 유지하고 오류를 표시합니다. 기준 파일이 없으면 기본 텍스트를 만듭니다. TASK-004 또는 TASK-006 기본값과 바이트 단위로 같은 파일만 한 번 갱신하며 수정된 파일은 유지합니다.
