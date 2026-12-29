# Account and model commands

Commands that other programs use to read and change the account pool and the model list.
The admin dashboard and `botdash` (in `jesusvillota/config`) are the interactive views.

## `shunt pool`

Print one snapshot from `GET /admin/api/pool`. This read-only command is included in the default build. A read-tier admin token is enough.

```bash
shunt pool --config /path/to/shunt.toml
shunt pool --url http://127.0.0.1:3001 --json
shunt pool --json --client goal-y
```

Text output has one section per provider and one line per account: name, availability, 5h/7d utilization and reset countdowns, and active cooldowns. Antigravity shows each reported `quota_buckets` label, remaining percentage, and reset countdown. Weekly-only quota stays weekly-only. Missing readings show a dash.

`--json` prints the gateway snapshot unchanged, including unknown fields. `--url` overrides the URL derived from the configured bind. Token lookup uses `--token`, then `SHUNT_ADMIN_TOKEN`, the first entry of `SHUNT_ADMIN_TOKENS`, and `~/.shunt/admin-token`. `--header` defaults to `x-shunt-admin-token`. Missing or refused tokens and unreachable gateways print a one-line error to stderr and exit non-zero.

`--client goal-y` lists only the accounts configured for `goal-y` in `[server.auth.clients.goal-y].accounts.<provider>`. A provider without an entry for that client lists all accounts. An unknown client, or no `--client`, lists all accounts. This applies to text and JSON output; the JSON shape stays the same.

The command performs one GET and exits; it does not change accounts or config.

## Changing accounts

`shunt admin <METHOD> <path>` makes one call to the admin API of a running gateway with the saved
admin token. Changes need a write-tier token and `[server.admin]` (`shunt dashboard setup` does it
in one step). The paths below are under `/admin/api`:

| Call | Effect |
| :-- | :-- |
| `PATCH /providers/{provider}/accounts/{name}` `{"disabled": true}` | Stop an account: no requests and no background calls, saved in `shunt.toml`. `false` starts it again |
| `PATCH /pool/{provider}/accounts/{account_ref}` `{"paused": true}` | Pause an account until the gateway restarts |
| `PUT /providers/{provider}/ranking` `{"order": [names]}` | Save a custom order as each account's `priority`; `DELETE` returns to balanced |
| `PATCH /pool` `{"sort_by_weekly_reset": true, "provider": "codex"}` | Rank by soonest weekly reset, until the gateway restarts |
| `PUT`, `DELETE /providers/{provider}/accounts/{name}` | Add an account to, or remove it from, the provider's list and client pins |

## Config edits: what is and is not touched

No edit saves a file the gateway would refuse to load (the admin API,
`shunt client` and `shunt sync-routes` alike). The edit fails with the reason. If
the file already fails to load, the message says that the gateway is running an
older config; fix the file, then retry. The check reads the editing process's
environment, so `${VAR}` references must resolve there too.

Edits are made with a format-preserving TOML editor — comments and layout stay. Only
`[providers.<name>]` tables are edited; a provider defined through `[[upstreams]]` is
refused with a message. Editing a provider that lists no accounts (so the gateway was
pooling the whole store) first lists every account, otherwise writing priorities would
silently shrink the pool; that provider then pools exactly its listed accounts, so a
store account added later must be added to the list. YAML configs are not
edited.

## Choosing which models `goal` and `/delegate-cli` use

`shunt model-prefs` reads and changes the list behind `shunt models`, with JSON output:

```bash
shunt model-prefs show
shunt model-prefs set codex gpt-6.1-sol off
shunt model-prefs filter on
```

While the filter is on, the `goal` tool and `/delegate-cli` see only the models that are on (they
read them with `shunt models --json`); while it is off they see everything. By default the newest
version of each model family is on and every effort level of it stays on (`gpt-6.2-sol` on,
`gpt-6.1-sol` off). A model with no version in its name stays on. Your changes are stored as
overrides in `~/.shunt/models.json`, so a new model release can still move the default. Switching a
Codex model also runs `shunt sync-routes`, which points each Codex alias route at the newest model
that is on and updates the version in its matching picker label (see `docs/codex-configuration.md`).

`show` also reports each OpenCode free model's status, read from the last 5 MB of this machine's
`~/.local/share/opencode/log/opencode.log`:

- **reachable** — the newest log line for the model is a request start (`message=stream`);
- **rate limited** — the newest line is a rate-limit error, shown with the age of that error;
- **unknown** — the model has no line in the last 24 hours, or its newest line is a non-rate-limit
  error (overload, outage, country block, billing).

The line shapes and the state rule are in `docs/notes/opencode-log-format.md`.

### Reranking the OpenCode models

`shunt model-prefs rerank` ranks the OpenCode models and waits for the result (a run that does not
finish in 10 minutes is killed).
The OpenCode rerank asks the agent for one best-first order: `{"order": ["opencode/<id>", ...]}`. The prompt includes the live model ids and the exact text from `~/.shunt/opencode-rank-criteria.md`. This file accepts any plain text. The default asks for agentic coding in real repositories: reading code, editing files, running tools and tests, and following instructions. It also asks for current benchmarks, especially agentic-coding benchmarks. Shunt drops unknown ids, removes duplicates, and appends missing live ids in catalog order. `shunt models opencode --json` includes `rank`; `opencode_rank` stores only `ranked_at` and `order`. Old `scores` data is ignored on load and dropped on the next save. Invalid JSON, a timeout, or a missing `order` array keeps the old ranking and shows the error. A missing criteria file gets the default text. Files byte-identical to the TASK-004 or TASK-006 defaults are rewritten once; edited files stay unchanged.

`shunt model-prefs ranker <platform> [--model MODEL] [--effort EFFORT]` chooses the ranker, and
`shunt model-prefs ranker-models <platform>` lists its choices. Codex lists each model's supported
effort levels. Claude offers the latest `sonnet`, `opus` and `haiku` aliases. OpenCode offers no
effort selection. Omitting the model uses the CLI default.

The choice is stored in the `ranker` key of `~/.shunt/models.json`, for example:

```json
{"ranker": {"platform": "codex", "model": "gpt-6-sol", "effort": "high"}}
```

Both `model` and `effort` are optional. Existing strings such as `"ranker": "claude"` still run the
TASK-004 command unchanged. An unrelated preference edit preserves that string; only a ranker
selection writes the object form. The default remains `claude` with its CLI defaults and web search.

| Platform | Model argument | Effort argument |
| --- | --- | --- |
| `claude` | `--model MODEL` | `--effort EFFORT` |
| `codex` | `-m MODEL` | `-c 'model_reasoning_effort="EFFORT"'` |
| `opencode` | `-m MODEL` | Ignored: the installed `opencode run --help` exposes no effort flag |
| `agy` | `claude -p --model MODEL` | `--effort EFFORT` through Claude |

These arguments were checked against the installed CLIs' help. No `--variant` flag is invented for
OpenCode. AGY keeps `claude-gemini-3.8-flash-medium-via-antigravity` when no model is selected;
a selected model overrides it. The criteria come from
`~/.shunt/opencode-rank-criteria.md`, written with the current default text when absent, so
the criteria can change without a code change. `chatgptweb` is refused: it needs a
browser session that shunt cannot start. `shunt models opencode` prints the same order, and
`shunt models opencode --json` carries a `rank` number on each model.
