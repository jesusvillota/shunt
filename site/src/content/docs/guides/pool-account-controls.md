---
title: Pool Account Controls
description: Pause an individual pool account and rank available accounts by soonest quota reset — both from the admin dashboard, at runtime, with no config edit or restart.
---

Two runtime controls sit on top of account-pool selection ([Anthropic Multi-Account](/guides/anthropic-multi-account/), [Codex Multi-Account](/guides/codex-multi-account/)): pausing a single account, and ranking available accounts by soonest quota reset instead of burn-rate headroom. Both are operated from the admin dashboard's "Managed pool health" table, or directly against the admin API. Both are memory-only — a restart clears them — so neither touches `shunt.toml`.

## Pausing an account

Pausing excludes one account from selection exactly as its config-side `disabled = true` would, without editing `shunt.toml` or signing the account out. The credential and its quota history are untouched; a paused account simply never appears as a selection candidate until resumed.

This is different from `disabled`:

| | `disabled` (config) | `paused` (runtime) |
| :-- | :-- | :-- |
| Set via | `shunt.toml`, reloaded | Admin dashboard or `PATCH /admin/api/pool/{provider}/accounts/{account_ref}` |
| Survives a restart | Yes | No |
| Use case | Stop every call to an account until you start it again | Temporary operator intervention — pull an account aside for a few minutes without a config round-trip |

From the dashboard: open **Manage pool accounts → Managed pool health**, and click **Pause** on the account's row. Its state shows as `paused`; click **Resume** to bring it back. Both buttons require a write-tier admin session.

Directly against the API (write-tier credential required):

The `account_ref` is the opaque identifier returned on each account object by `GET /admin/api/pool`. Use it rather than the display `name`, so distinct accounts that share a name remain independently addressable.

```bash
curl -X PATCH "$SHUNT_URL/admin/api/pool/anthropic/accounts/$ACCOUNT_REF" \
  -H "x-shunt-admin-token: $ADMIN_TOKEN" \
  -H "content-type: application/json" \
  -d '{"paused": true}'
```

Set `"paused": false` to resume. See [`PATCH /admin/api/pool/{provider}/accounts/{account_ref}`](/reference/endpoints/) for the full endpoint reference.

## Stopping an account

Stop an account when the provider must receive nothing from it, for example after a Terms of Service block on a sibling account. A stopped account (`disabled = true`) is never selected, and shunt makes no background call for it: no usage poll, window priming, token refresh, project discovery, probe or plan lookup. The admin login and refresh routes answer `409` for it. The setting is saved in `shunt.toml`, so it survives a restart.

```bash
echo '{"disabled":true}' | shunt admin PATCH /providers/antigravity/accounts/work --body-stdin
```

Send `{"disabled":false}` to start it again. Providers that share the login store (same `auth`) treat the account as stopped too, matched by name. The stop applies once the gateway reloads the file, usually within a second; a request or poll already under way finishes. `shunt login` is a manual command and is not blocked. When the provider listed no accounts, stopping one first lists all of them, so later logins must be added to the list.

In `shunt pool --json`, `disabled` means stopped, `tos_blocked` means Google blocked the account, and `paused` means a runtime pause. The three are independent.

## Ranking by soonest reset

`[server.pool] sort_by_reset` (default `false`) changes how the *available* tier is ordered: instead of largest projected burn-rate headroom, accounts sort by their earliest known quota reset (ascending — the account that recovers soonest is tried first; an account with no reset signal sorts last). The idea is to drain the account that will replenish earliest, keeping accounts with later resets in reserve as buffers.

`[server.pool]` — and therefore this setting — is process-wide, not per-provider, so toggling it affects every pooled provider at once.

Set it in `shunt.toml`:

```toml
[server.pool]
sort_by_reset = true
```

Or toggle it at runtime from the dashboard's checkbox above the pool table ("Rank available accounts by soonest quota reset instead of burn-rate headroom"), or directly:

```bash
curl -X PATCH "$SHUNT_URL/admin/api/pool" \
  -H "x-shunt-admin-token: $ADMIN_TOKEN" \
  -H "content-type: application/json" \
  -d '{"sort_by_reset": true}'
```

A runtime toggle overrides the config file's value until cleared or the process restarts, at which point the config file's own value applies again. To clear an override explicitly without restarting, send `null`:

```bash
curl -X PATCH "$SHUNT_URL/admin/api/pool" \
  -H "x-shunt-admin-token: $ADMIN_TOKEN" \
  -H "content-type: application/json" \
  -d '{"sort_by_reset": null}'
```

Omitting the field entirely is a no-op — it leaves the current override (or its absence) untouched; only an explicit `null` clears it.

`GET /admin/api/pool` reports the effective value (override or config) as a top-level `sort_by_reset` boolean. This setting has no effect at all while `[server.pool]` itself is absent — the legacy selection path it would otherwise change never runs — so both the runtime toggle and `GET /admin/api/pool`'s reported value are inert until `[server.pool]` exists.

## Ranking by soonest weekly reset

`[server.pool] sort_by_weekly_reset` (default `false`) narrows that ordering to the weekly window alone: instead of the earliest reset across all windows, available accounts sort by their governing weekly reset (`7d`, or `7d_oi` for Fable models) ascending — the account whose weekly limit replenishes soonest is tried first; an account with no weekly reset signal sorts last. The idea is to burn down the accounts closest to their weekly refill first, holding the others back. When both flags are set, the weekly-reset order wins.

Set it in `shunt.toml`:

```toml
[server.pool]
sort_by_weekly_reset = true
```

Or toggle it at runtime, directly:

```bash
curl -X PATCH "$SHUNT_URL/admin/api/pool" \
  -H "x-shunt-admin-token: $ADMIN_TOKEN" \
  -H "content-type: application/json" \
  -d '{"sort_by_weekly_reset": true}'
```

Like `sort_by_reset`, the runtime toggle overrides the config file's value until cleared or the process restarts; send `null` to clear it explicitly, and omitting the field is a no-op. Add `"provider": "<name>"` to the body to set the override for that provider only; it wins over the process-wide value. An unknown provider name returns `404` and changes nothing. `GET /admin/api/pool` reports the effective value as a top-level `sort_by_weekly_reset` boolean (and per provider, on each provider object), and the setting is likewise inert while `[server.pool]` itself is absent.

## Custom ranking

A custom order is a strict waterfall for new conversations: each account's `priority` in `shunt.toml`, `1` first. `PUT` saves an order that lists every account of the provider once; `DELETE` removes the priorities and returns to balanced selection.

```bash
echo '{"order":["work","home"]}' | shunt admin PUT /providers/anthropic/ranking --body-stdin
shunt admin DELETE /providers/anthropic/ranking
```

## Choosing which models `goal` and `/delegate-cli` use

`shunt model-prefs` switches codex, opencode and agy models on or off. While the filter is on, the `goal` tool and `/delegate-cli` see only the models that are on (they read them with `shunt models --json`); `goal` refuses a route that names a model that is off. By default the newest version of each model family is on. Your changes are stored as overrides in `~/.shunt/models.json`. Switching a Codex model also runs `shunt sync-routes`.

```bash
shunt model-prefs show
shunt model-prefs set codex gpt-6.1-sol off
shunt model-prefs filter on
shunt model-prefs ranker codex --model gpt-6-sol --effort high
shunt model-prefs rerank
```

`show` also reports each OpenCode free model's status (`reachable`, `rate limited` or `unknown`), read from this machine's `~/.local/share/opencode/log/opencode.log`.

`ranker` chooses the platform, model and effort that rank the OpenCode models (`claude` by default), saved as the `ranker` key of `~/.shunt/models.json`. `ranker-models <platform>` lists the choices. Claude and AGY pass `--model` and `--effort`; Codex passes `-m` and `-c 'model_reasoning_effort="high"'`; OpenCode takes a model only. `chatgptweb` is refused because shunt cannot start its browser session.

The OpenCode rerank asks the agent for one best-first order: `{"order": ["opencode/<id>", ...]}`. The prompt includes the live model ids and the exact text from `~/.shunt/opencode-rank-criteria.md`. This file accepts any plain text. The default asks for agentic coding in real repositories: reading code, editing files, running tools and tests, and following instructions. It also asks for current benchmarks, especially agentic-coding benchmarks. Shunt drops unknown ids, removes duplicates, and appends missing live ids in catalog order. `shunt models opencode --json` includes `rank`; `opencode_rank` stores only `ranked_at` and `order`. Old `scores` data is ignored on load and dropped on the next save. Invalid JSON, a timeout, or a missing `order` array keeps the old ranking and shows the error. A missing criteria file gets the default text. Files byte-identical to the TASK-004 or TASK-006 defaults are rewritten once; edited files stay unchanged.
