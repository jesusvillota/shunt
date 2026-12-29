---
title: プールアカウント制御
description: 個々のプールアカウントを一時停止し、利用可能なアカウントをクォータのリセットが最も早い順に並べ替える — どちらも管理ダッシュボードからランタイムで、設定変更や再起動なしに。
---

アカウントプールの選択([Anthropic マルチアカウント](/ja/guides/anthropic-multi-account/)、[Codex マルチアカウント](/ja/guides/codex-multi-account/))の上に、2 つのランタイム制御があります。単一アカウントの一時停止と、利用可能なアカウントをバーンレートのヘッドルームではなくクォータのリセットが最も早い順に並べ替えることです。どちらも管理ダッシュボードの「Managed pool health」テーブルから、または管理 API を直接呼び出して操作します。どちらもメモリ上のみの状態です — 再起動すると消えるため、`shunt.toml` には一切触れません。

## アカウントの一時停止

一時停止は、設定側の `disabled = true` と同様にアカウントを選択対象から除外しますが、`shunt.toml` を編集したりアカウントをサインアウトさせたりしません。資格情報とクォータ履歴はそのまま維持され、一時停止されたアカウントは再開されるまで選択候補として現れません。

`disabled` との違い:

| | `disabled`(設定) | `paused`(ランタイム) |
| :-- | :-- | :-- |
| 設定方法 | `shunt.toml`、リロードが必要 | 管理ダッシュボードまたは `PATCH /admin/api/pool/{provider}/accounts/{account_ref}` |
| 再起動後も維持 | はい | いいえ |
| ユースケース | 再開するまでアカウントへの呼び出しをすべて止める | 設定の往復なしに、しばらくの間アカウントを外しておく一時的な運用介入 |

ダッシュボードから: **Manage pool accounts → Managed pool health** を開き、該当アカウントの行の **Pause** をクリックします。状態が `paused` と表示され、**Resume** をクリックすると復帰します。どちらのボタンも write 権限の管理セッションが必要です。

API を直接呼び出す場合(write 権限の資格情報が必要):

`account_ref` は `GET /admin/api/pool` の各 account オブジェクトに含まれる不透明な識別子です。表示名 `name` ではなくこの値を使うため、同名の別アカウントも個別に操作できます。

```bash
curl -X PATCH "$SHUNT_URL/admin/api/pool/anthropic/accounts/$ACCOUNT_REF" \
  -H "x-shunt-admin-token: $ADMIN_TOKEN" \
  -H "content-type: application/json" \
  -d '{"paused": true}'
```

再開するには `"paused": false` を設定します。エンドポイントの完全なリファレンスは [`PATCH /admin/api/pool/{provider}/accounts/{account_ref}`](/ja/reference/endpoints/) を参照してください。

## アカウントの停止

プロバイダーがそのアカウントから何も受け取ってはならない場合は、アカウントを停止します。停止したアカウント(`disabled = true`)は選択されず、shunt は使用量のポーリング、ウィンドウのプライミング、トークン更新、プロジェクト検出、プローブ、プラン照会などのバックグラウンド呼び出しも行いません。管理 API のログインと更新のルートは `409` を返します。設定は `shunt.toml` に保存されるため、再起動後も維持されます。

```bash
echo '{"disabled":true}' | shunt admin PATCH /providers/antigravity/accounts/work --body-stdin
```

再開するには `{"disabled":false}` を送ります。ログインストアを共有するプロバイダー(同じ `auth`)も、同じ名前のアカウントを停止扱いにします。ゲートウェイがファイルを再読み込みすると(通常 1 秒以内)反映されます。実行中のリクエストやポーリングは最後まで実行されます。手動コマンドの `shunt login` はブロックされません。プロバイダーがアカウントを列挙していなかった場合、停止時に全アカウントが列挙されるため、後でログインしたアカウントは一覧に追加する必要があります。

`shunt pool --json` では、`disabled` は停止、`tos_blocked` は Google によるブロック、`paused` はランタイムの一時停止を表し、互いに独立しています。

## リセットが最も早い順に並べ替える

`[server.pool] sort_by_reset`(デフォルト `false`)は *available* 階層の並べ替え方法を変更します。予測されるバーンレートのヘッドルームが最大のものではなく、既知のクォータリセットが最も早いアカウントから順に並べます(昇順 — 最も早く回復するアカウントが最初に試され、リセットの兆候がないアカウントは最後に並びます)。狙いは、最も早く補充されるアカウントから消費し、リセットが遅いアカウントは予備として残しておくことです。

`[server.pool]` は — したがってこの設定も — プロバイダー単位ではなくプロセス全体に適用されるため、切り替えるとプールされたすべてのプロバイダーに同時に影響します。

`shunt.toml` で設定する場合:

```toml
[server.pool]
sort_by_reset = true
```

または、プールテーブルの上にあるダッシュボードのチェックボックス(「Rank available accounts by soonest quota reset instead of burn-rate headroom」)でランタイムに切り替えるか、直接呼び出します:

```bash
curl -X PATCH "$SHUNT_URL/admin/api/pool" \
  -H "x-shunt-admin-token: $ADMIN_TOKEN" \
  -H "content-type: application/json" \
  -d '{"sort_by_reset": true}'
```

ランタイムの切り替えは、解除されるかプロセスが再起動されるまで設定ファイルの値を上書きし、その後は再び設定ファイル自身の値が適用されます。再起動せずに明示的にオーバーライドを解除するには `null` を送信します:

```bash
curl -X PATCH "$SHUNT_URL/admin/api/pool" \
  -H "x-shunt-admin-token: $ADMIN_TOKEN" \
  -H "content-type: application/json" \
  -d '{"sort_by_reset": null}'
```

フィールドを完全に省略すると何もしません — 現在のオーバーライド(またはその不在)をそのまま残します。明示的な `null` だけが解除します。

`GET /admin/api/pool` は有効な値(オーバーライドまたは設定値)をトップレベルの `sort_by_reset` ブール値として報告します。`[server.pool]` 自体が存在しない場合、この設定はまったく効果を持ちません — この設定が変更するはずのレガシー選択パス自体が実行されないためです — したがって `[server.pool]` が存在するまでは、ランタイムの切り替えも `GET /admin/api/pool` が報告する値も意味を持ちません。

## 週間リセットが最も早い順に並べ替える

`[server.pool] sort_by_weekly_reset`(デフォルト `false`)は、その並べ替えを週間ウィンドウに絞ります。全ウィンドウの中で最も早いリセットではなく、利用可能なアカウントを管理対象の週間リセット(`7d`、Fable モデルでは `7d_oi`)の昇順に並べます — 週間制限が最も早く補充されるアカウントが最初に試され、週間リセットの兆候がないアカウントは最後に並びます。狙いは、週間補充が最も近いアカウントから消費し、残りは予備として残すことです。両方のフラグが設定された場合、週間リセット順が優先されます。

`shunt.toml` で設定:

```toml
[server.pool]
sort_by_weekly_reset = true
```

または直接ランタイムに切り替え:

```bash
curl -X PATCH "$SHUNT_URL/admin/api/pool" \
  -H "x-shunt-admin-token: $ADMIN_TOKEN" \
  -H "content-type: application/json" \
  -d '{"sort_by_weekly_reset": true}'
```

`sort_by_reset` と同様に、ランタイムの切り替えは解除されるかプロセスが再起動するまで設定ファイルの値を上書きします。明示的に解除するには `null` を送り、フィールドの省略は何もしません。ボディに `"provider": "<name>"` を加えると、上書きはそのプロバイダーだけに適用され、プロセス全体の値より優先されます。存在しないプロバイダー名は `404` を返し、何も変更しません。`GET /admin/api/pool` は有効な値をトップレベルの `sort_by_weekly_reset` ブール値(および各プロバイダーオブジェクトの値)として報告し、`[server.pool]` 自体が存在しない場合、この設定もまったく効果を持ちません。

## カスタム順位

カスタム順序は新しい会話に適用される厳密な順番で、`shunt.toml` の各アカウントの `priority`(`1` が最優先)です。`PUT` はプロバイダーの全アカウントを一度ずつ列挙した順序を保存し、`DELETE` は優先順位を削除してバランス選択に戻します。

```bash
echo '{"order":["work","home"]}' | shunt admin PUT /providers/anthropic/ranking --body-stdin
shunt admin DELETE /providers/anthropic/ranking
```

## `goal` と `/delegate-cli` が使うモデルを選ぶ

`shunt model-prefs` は codex・opencode・agy のモデルを ON/OFF します。フィルターが ON の間、`goal` ツールと `/delegate-cli` は ON のモデルだけを見ます(`shunt models --json` で読みます)。`goal` は OFF のモデルを指定したルートを拒否します。既定では各モデルファミリーの最新バージョンが ON です。選択は `~/.shunt/models.json` に保存されます。Codex モデルを切り替えると `shunt sync-routes` も実行されます。

```bash
shunt model-prefs show
shunt model-prefs set codex gpt-6.1-sol off
shunt model-prefs filter on
shunt model-prefs ranker codex --model gpt-6-sol --effort high
shunt model-prefs rerank
```

`show` は、このマシンの `~/.local/share/opencode/log/opencode.log` から読み取った各 OpenCode 無料モデルの状態(`reachable`、`rate limited`、`unknown`)も返します。

`ranker` は OpenCode モデルをランキングするプラットフォーム、モデル、推論の努力レベルを選び(既定は `claude`)、`~/.shunt/models.json` の `ranker` キーに保存します。`ranker-models <platform>` は選択肢を一覧表示します。Claude と AGY は `--model` と `--effort`、Codex は `-m` と `-c 'model_reasoning_effort="high"'` を渡し、OpenCode はモデルのみ受け付けます。`chatgptweb` は shunt がブラウザーセッションを開始できないため拒否されます。

OpenCode の再ランキングでは、エージェントが最良のモデルから順に並べた一覧を一つ返します: `{"order": ["opencode/<id>", ...]}`。プロンプトには現在のモデル ID と `~/.shunt/opencode-rank-criteria.md` の原文を含めます。このファイルは自由なプレーンテキストで記述できます。既定の基準は実際のリポジトリでのエージェントによるコーディングです。コードの読解、ファイル編集、ツールとテストの実行、指示への対応を評価します。最新のベンチマーク、特にエージェントによるコーディングのベンチマークも調べるよう求めます。Shunt は未知の ID と重複を除き、不足する現在の ID を一覧順で末尾に追加します。`shunt models opencode --json` は `rank` を含み、`opencode_rank` は `ranked_at` と `order` だけを保存します。旧 `scores` データは読み込み時に無視し、次の保存時に削除します。不正な JSON、タイムアウト、`order` 配列の欠落では以前の順位を保持し、エラーを表示します。基準ファイルがなければ既定のテキストを作成します。TASK-004 または TASK-006 の既定値とバイト単位で一致するファイルだけを一度更新し、編集済みファイルは保持します。
