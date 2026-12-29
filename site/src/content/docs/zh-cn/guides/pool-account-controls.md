---
title: 账户池控制
description: 暂停单个账户池账户,并按配额最快重置的顺序对可用账户排序 —— 两者都可在管理仪表盘中于运行时完成,无需改配置或重启。
---

在账户池选择([Anthropic 多账户](/zh-cn/guides/anthropic-multi-account/)、[Codex 多账户](/zh-cn/guides/codex-multi-account/))之上,有两个运行时控制:暂停单个账户,以及让可用账户按配额最快重置的顺序排序,而不是按燃烧速率余量排序。两者都通过管理仪表盘的 "Managed pool health" 表格操作,或直接调用管理 API。两者都只存在于内存中 —— 重启即清空,因此都不会改动 `shunt.toml`。

## 暂停一个账户

暂停会像配置侧的 `disabled = true` 一样把账户排除在选择之外,但不会编辑 `shunt.toml`,也不会把账户登出。凭证和配额历史都原样保留;被暂停的账户在恢复之前不会出现在候选列表中。

它与 `disabled` 不同:

| | `disabled`(配置) | `paused`(运行时) |
| :-- | :-- | :-- |
| 设置方式 | `shunt.toml`,需要重载 | 管理仪表盘或 `PATCH /admin/api/pool/{provider}/accounts/{account_ref}` |
| 重启后是否保留 | 是 | 否 |
| 使用场景 | 在重新启用之前停止对该账户的所有调用 | 无需往返配置文件,临时把某个账户挪开一会儿 |

在仪表盘中:打开 **Manage pool accounts → Managed pool health**,点击该账户行的 **Pause**。其状态会显示为 `paused`;点击 **Resume** 即可恢复。这两个按钮都需要 write 级别的管理会话。

直接调用 API(需要 write 级别凭证):

`account_ref` 是 `GET /admin/api/pool` 每个 account 对象返回的不透明标识符。使用它而不是显示名称 `name`，可以分别控制同名但不同的账户。

```bash
curl -X PATCH "$SHUNT_URL/admin/api/pool/anthropic/accounts/$ACCOUNT_REF" \
  -H "x-shunt-admin-token: $ADMIN_TOKEN" \
  -H "content-type: application/json" \
  -d '{"paused": true}'
```

设置 `"paused": false` 即可恢复。完整端点参考见 [`PATCH /admin/api/pool/{provider}/accounts/{account_ref}`](/zh-cn/reference/endpoints/)。

## 停用账户

当提供方不应收到某个账户的任何调用时，停用该账户。已停用的账户（`disabled = true`）不会被选中，shunt 也不会为它发起后台调用：不轮询用量、不预热窗口、不刷新令牌、不发现项目、不探测、不查询套餐。管理 API 的登录和刷新路由返回 `409`。该设置保存在 `shunt.toml` 中，重启后仍然有效。

```bash
echo '{"disabled":true}' | shunt admin PATCH /providers/antigravity/accounts/work --body-stdin
```

发送 `{"disabled":false}` 重新启用。共享同一登录存储（相同 `auth`）的提供方也会把同名账户视为已停用。网关重新加载文件后生效（通常在一秒内）；正在进行的请求或轮询会执行完。手动命令 `shunt login` 不受限制。如果提供方原本没有列出账户，停用时会先列出全部账户，因此之后登录的账户需要手动加入列表。

在 `shunt pool --json` 中，`disabled` 表示已停用，`tos_blocked` 表示被 Google 封禁，`paused` 表示运行时暂停，三者相互独立。

## 按最快重置排序

`[server.pool] sort_by_reset`(默认 `false`)会改变 *available* 层的排序方式:不再按预计的燃烧速率余量最大排序,而是按已知的最早配额重置时间升序排序(最先恢复的账户被最先尝试;没有重置信号的账户排在最后)。这样做的思路是先耗尽最快恢复的账户,把重置更晚的账户留作缓冲。

`[server.pool]` —— 以及这个设置 —— 是进程级的,不是按 provider 划分的,因此切换它会同时影响池中的所有 provider。

在 `shunt.toml` 中设置:

```toml
[server.pool]
sort_by_reset = true
```

或者通过账户池表格上方的仪表盘复选框("Rank available accounts by soonest quota reset instead of burn-rate headroom")在运行时切换,或直接调用:

```bash
curl -X PATCH "$SHUNT_URL/admin/api/pool" \
  -H "x-shunt-admin-token: $ADMIN_TOKEN" \
  -H "content-type: application/json" \
  -d '{"sort_by_reset": true}'
```

运行时切换会覆盖配置文件中的值,直到被清除或进程重启,此后又会恢复应用配置文件自身的值。要在不重启的情况下显式清除覆盖值,发送 `null`:

```bash
curl -X PATCH "$SHUNT_URL/admin/api/pool" \
  -H "x-shunt-admin-token: $ADMIN_TOKEN" \
  -H "content-type: application/json" \
  -d '{"sort_by_reset": null}'
```

完全省略该字段不会有任何效果 —— 会保留当前的覆盖值(或其缺失状态)不变;只有显式的 `null` 才会清除它。

`GET /admin/api/pool` 会以顶层的 `sort_by_reset` 布尔值报告当前生效的值(覆盖值或配置值)。若 `[server.pool]` 本身不存在,这个设置完全不起作用 —— 它原本要改变的旧版选择路径根本不会运行 —— 因此在 `[server.pool]` 存在之前,运行时切换和 `GET /admin/api/pool` 报告的值都没有意义。

## 按周重置最早排序

`[server.pool] sort_by_weekly_reset`(默认 `false`)把上述排序收窄到按周窗口:不再按所有窗口中最早的重置时间,而是按管理性周重置(`7d`,Fable 模型为 `7d_oi`)升序对可用账户排序 —— 周配额最先恢复的账户被最先尝试;没有周重置信号的账户排在最后。这样做的思路是先耗尽离周配额回满最近的账户,把其余账户留作缓冲。两个标志同时设置时,按周重置的顺序优先。

在 `shunt.toml` 中设置:

```toml
[server.pool]
sort_by_weekly_reset = true
```

或直接在运行时切换:

```bash
curl -X PATCH "$SHUNT_URL/admin/api/pool" \
  -H "x-shunt-admin-token: $ADMIN_TOKEN" \
  -H "content-type: application/json" \
  -d '{"sort_by_weekly_reset": true}'
```

与 `sort_by_reset` 一样,运行时切换会覆盖配置文件的值,直到被清除或进程重启;显式清除请发送 `null`,省略该字段则为空操作。在请求体中加入 `"provider": "<name>"` 可让覆盖值只作用于该提供商,且优先于进程级的值。未知的 provider 名称会返回 `404`,且不做任何更改。`GET /admin/api/pool` 会以顶层的 `sort_by_weekly_reset` 布尔值(以及每个提供商对象上的值)报告生效值;若 `[server.pool]` 本身不存在,该设置同样完全不起作用。

## 自定义排名

自定义顺序是对新会话生效的严格递补顺序，即 `shunt.toml` 中每个账户的 `priority`（`1` 最优先）。`PUT` 保存一个将该提供方的每个账户各列一次的顺序；`DELETE` 删除优先级，恢复均衡选择。

```bash
echo '{"order":["work","home"]}' | shunt admin PUT /providers/anthropic/ranking --body-stdin
shunt admin DELETE /providers/anthropic/ranking
```

## 选择 `goal` 和 `/delegate-cli` 使用的模型

`shunt model-prefs` 开关 codex、opencode、agy 的模型。过滤器开启时，`goal` 工具和 `/delegate-cli` 只能看到已开启的模型（通过 `shunt models --json` 读取），`goal` 会拒绝指定了已关闭模型的路由。默认情况下，每个模型系列的最新版本为开启。你的选择保存在 `~/.shunt/models.json`。切换 Codex 模型时会同时运行 `shunt sync-routes`。

```bash
shunt model-prefs show
shunt model-prefs set codex gpt-6.1-sol off
shunt model-prefs filter on
shunt model-prefs ranker codex --model gpt-6-sol --effort high
shunt model-prefs rerank
```

`show` 还会报告从本机 `~/.local/share/opencode/log/opencode.log` 读取的每个 OpenCode 免费模型的状态（`reachable`、`rate limited` 或 `unknown`）。

`ranker` 选择为 OpenCode 模型排名的平台、模型和推理强度（默认 `claude`），保存为 `~/.shunt/models.json` 的 `ranker` 键。`ranker-models <platform>` 列出可选项。Claude 和 AGY 传入 `--model`、`--effort`；Codex 传入 `-m` 和 `-c 'model_reasoning_effort="high"'`；OpenCode 只接受模型。`chatgptweb` 会被拒绝，因为 shunt 无法启动其浏览器会话。

OpenCode 排名代理只返回一个从最佳模型开始的顺序：`{"order": ["opencode/<id>", ...]}`。提示包含当前模型 ID 和 `~/.shunt/opencode-rank-criteria.md` 的原文。此文件可使用任意纯文本。默认标准是在真实代码仓库中执行代理编码的能力：阅读代码、编辑文件、运行工具和测试、遵循指令。同时要求查找最新基准，尤其是代理编码基准。Shunt 删除未知 ID 和重复项，并按列表顺序在末尾补上缺失的当前 ID。`shunt models opencode --json` 包含 `rank`；`opencode_rank` 仅保存 `ranked_at` 和 `order`。旧 `scores` 数据在加载时忽略，在下次保存时删除。JSON 无效、超时或缺少 `order` 数组时保留旧排名并显示错误。标准文件不存在时创建默认文本。只有与 TASK-004 或 TASK-006 默认内容逐字节相同的文件才会更新一次；已编辑的文件保持不变。
