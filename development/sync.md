# Pinohub Sync（フォルダの同期）

最終更新: 未リリース

サーバーを中心に、指定したフォルダをデバイス間で同じ内容に保つ。サーバーの原本は共有の `public/` の中の普通のファイルで、SMB でも同じものが見える。このリポジトリにあるのは、サーバーと共通の型と規則、デバイスのエンジンまで。サーバー（pino-works-server）と、アプリの画面はまだ無い。

| クレート | 内容 |
| --- | --- |
| `crates/sync-protocol`（MIT） | API の型（`api`・型）、名前の規則（`path`）、除外（`exclude`）、内容のハッシュ（`hash`）、サーバーとデバイスで同じにする判定（`rules`） |
| `crates/sync-core`（MIT） | デバイスのエンジン。Tauri に依存しない。`http` は実サーバーのクライアント、`test-support` はメモリー上のサーバーと通しの試験 |

型の定義が正。下は、型だけでは分からない約束を書く。

## 用語

- **同期フォルダ**: `public/` の中の 1 つのフォルダ。ID と設定（競合の扱い、追加の除外）を持つ。設定は全デバイスで同じ。
- **内容**: SHA-256（小文字の 16 進数）で指定する。
- **エントリー**（`Entry`）: 1 つのパスの今の状態。ファイル、フォルダ、削除の記録のどれか。
- **版**（`version`）: エントリーの状態ごとの識別子。操作は「元にした版」を付ける。
- **通し番号と乱数**（`Cursor`）: 同期フォルダごとの変更の位置。番号ごとに乱数を持ち、サーバーの DB が古いコピーに戻ったことをデバイスが検出する。

## API

`/pinohub/api/sync`。JSON の項目名は camelCase。利用者の確認は pinohub の他の API と同じ（Tailscale）。デバイスは `x-pino-device` に pinohub のデバイス ID を付ける。`{id}` と `{conflict}` は、URL のパスにそのまま置ける文字列にする。

| メソッドとパス | 本文 → 応答 |
| --- | --- |
| `GET /folders` | → `FolderList` |
| `POST /folders` | `CreateFolder` → `FolderInfo` |
| `PATCH /folders/{id}` | `UpdateFolder` → `FolderInfo` |
| `DELETE /folders/{id}` | → 204 |
| `GET /folders/{id}/changes?since=&headSeq=&headNonce=` | → `ChangesResponse` |
| `POST /folders/{id}/content/missing` | `MissingRequest` → `MissingResponse` |
| `PUT /folders/{id}/content/{hash}` | 内容（`Content-Length` あり） → 204 |
| `GET /folders/{id}/content/{hash}` | → 内容 |
| `POST /folders/{id}/commit` | `CommitRequest` → `CommitResponse` |
| `GET /folders/{id}/conflicts` | → `ConflictList`（各競合の `current` は今のエントリー） |
| `POST /folders/{id}/conflicts/{conflict}/resolve` | `ResolveRequest` → 204 |
| `GET /folders/{id}/versions?path=` | → `VersionList`（新しい順） |
| `POST /folders/{id}/restore` | `RestoreRequest` → `Entry` |
| `POST /folders/{id}/pending` | `PendingRequest` → 204 |

エラーは `{ "code", "message" }`。デバイスは `code` で区別する（`api::code`）。

| ステータス | `code` | 意味 |
| --- | --- | --- |
| 404 | `folder_not_found` | 登録されていない |
| 404 | `not_found` | 内容、競合、版が無い |
| 409 | `folder_missing` | 共有の中の場所にフォルダが無い |
| 409 | `folder_overlap` | 同期フォルダを含むか、その中にある |
| 409 | `stale` | 見ていた版が今の版ではない |
| 400 | `bad_request` | 除外の書式など |
| 422 | `hash_mismatch` | 受け取った内容がハッシュか長さと合わない |
| 503 | `storage_unavailable` | 共有の保存先の印が無い・違う |
| 507 | `insufficient_storage` | 空き容量が下限より少ない |

`commit` の中の操作を拒否する場合は、HTTP のエラーではなく、その操作の結果を `rejected`（`code` は `invalid_path`・`name_taken`・`excluded`）にする。

## サーバーの仕事

### 同期フォルダ

- パスは `public/` からの相対で、`path::check_path` を通るものに限る（`public/` 全体は指定できない）。同期フォルダの入れ子は `folder_overlap`。登録済みのパスは、そのフォルダを返す。
- フォルダが共有に無ければ作る。あるファイルは、応答の前に索引へ入れる。
- 解除は索引から外すだけで、ファイルは残す。

### 索引と変更の一覧

- パスごとに、今のエントリーを 1 件持つ。**削除の記録は消さない。** 記録が無いパスを、デバイスは削除と扱わず送り直す。
- 変更 1 件ごとに、通し番号（同期フォルダごとに 1 ずつ増える）と新しい乱数を付ける。`version` は状態ごとに重ならない文字列。
- ファイルやフォルダを記録するときは、無い親フォルダを先に記録する。削除の記録やファイルの下に、今あるエントリーを置かない。
- `changes`: `headSeq` と `headNonce` の組が自分の記録と合わなければ `reset: true`（変更は入れない）。合えば `seq > since` のエントリーを古い順に返す。1 回の件数は自由で、続きがあれば `more`。`next` は、続きがあれば最後の `seq`、無ければ `head.seq`。
- デバイスごとの `since` を記録する（段階 2 の版の整理と、通知の宛先に使う）。

### `commit`

操作は、同期フォルダのロック（と共有の書き込みのロック）の中で、順に 1 件ずつ適用する。1 件の失敗は、他の操作に影響しない。

1. 大量の変化を判定する（下）。該当して `allowMassChange` が無ければ、何も適用せず `refused` を返す。
2. パスを確認する。`path::check_path` を通らなければ `invalid_path`、除外なら `excluded`。新しく作る `put`・`mkdir` で、大文字小文字（と Unicode の正規化）のみ違う名前が同じ場所か親にあれば `name_taken`（`path::path_key`）。
3. 判定は `rules` を使う。

| 操作 | 判定 | 結果 |
| --- | --- | --- |
| `put` | 内容を受け取っていない | `missing_content` |
| | `decide_put` = `Unchanged` | `applied`（今のエントリー） |
| | `Write` | 今の版にして `applied` |
| | `KeepAsConflict` | 競合と版に保管して `conflict`（今の版はそのまま）。同じパスと内容の競合があれば、その ID を返す |
| | `KeepInHistory` | 版に保管して `superseded` |
| | `Stale`（フォルダがある、親がファイル） | `stale` |
| `mkdir` | `decide_mkdir` | `applied` か `stale` |
| `delete` | `decide_delete`（フォルダは空のときのみ） | `applied`（もう無い場合も）か `stale` |
| `archive` | 内容をパスの版に加える。今の版は変えない | `archived` |

- 原本は、一時ファイルに書いてから移動する。更新時刻は `modifiedMs`、実行の権限は `executable` にする。
- **競合の「最新を採用」**: `edited_ms` は、受け取った時刻から `editAgeMs` を引いたサーバーの時刻（無ければ「不明」）。共有への書き込みは `rules::edit_age(更新時刻, 前の版の at_ms, 今, 今)` で求める。不明な場合は、後から届いた方が今の版になる。
- `.obsidian/` の中は、どちらの設定でも競合にしない（`decide_put` が扱う）。

### 大量の変化

`rules::is_mass_change` に渡す数え方。

- `deleted`: 元の版が今の版のファイルと一致する `delete`。同じ内容の追加（今のファイルが無いパスへの `put`）と `rules::moved` で対にしたものは、数えない。
- `changed`: 元の版が今の版と一致し、内容が変わる `put`。
- `total`: 今のファイルの数。
- `empties`: 削除があり、`total + 追加の数 <= 削除の数`。

共有への直接の書き込みで該当した場合は、索引に入れずに `FolderState::NeedsConfirm` にする。`token` は、その変化の内容ごとに変える。`pending` の `apply` で索引に入れ、`restore` で共有を索引の状態に戻す。

### 版と競合

- 版の一覧には、削除（`content` なし）と、今の版にならなかった内容（競合、`superseded`、`archive`）も入れる。
- `restore`: `currentVersion` が今の版でなければ `stale`。指定した版の内容を今の版にする。
- `resolve`: `currentVersion`（見ていた今の版。削除されていれば無し）が違えば `stale`。`conflict` は競合の内容を今の版にする。`both` は `path::conflict_name(名前, 競合を送ったデバイス, "MM-DD HH.MM", n)` の空いている名前に置く。
- `author.device` は、`commit` の `device`。`resolve`・`restore` は、`x-pino-device` のデバイスが `hello` で伝えた名前。
- 段階 1 は、版と内容を削除しない。
- 段階 2 の版の整理で、競合で今の版にならなかった内容と、`base` が違う `put` で置き換えた版を、30 日より早く消さない（「最新を採用」で負けた内容は、今の版だった時間が短いことがある）。

### 共有への直接の書き込み

- `via: share` として記録する（`device`・`user` は空）。
- 書き込み中のファイルは読まない。閉じた後 5 秒変化がなく、コピーの前後で大きさと時刻が同じ場合に版にする。閉じられないまま 10 分変化が無い場合も版にする。
- **削除は、ファイルが無いことを確認できた場合のみ記録する。** 読めないフォルダ、保存先の印の不一致、同期フォルダ自体が無い場合は、削除にしない。
- 使えない名前、シンボリックリンク、特殊なファイル、除外は索引に入れない。索引にあるパスが読めなくなった場合は、前の状態を残す。大文字小文字のみ違う名前は、索引にある方を残す。
- 上書きされても前の版を戻せるように、索引に入れるときに内容を保管する。

### 保存先と通知

- `.pino-shared-id` が無い・違う場合は、ファイルを読み書きする要求に `storage_unavailable` を返し、照合も止める。
- 空きが 20 GB 未満なら、`PUT content` に `insufficient_storage` を返す。
- 変更を記録したら、その同期フォルダを `changes` で取得しているデバイス（変更した本人を除く）に push を送る。`app` は `api::PUSH_APP`、`data` は `api::Notice`、期限は `api::PUSH_TTL_SECONDS`。届かなくても、定期の取得でそろう。

## デバイスのエンジン（`sync-core`）

### 1 回の流れ

`Engine::sync_once`: フォルダと印の確認 → 中断の後始末 → 変更の取得 → ローカルの走査（削除がある場合は 2 回） → 3 者の比較 → 大量の変化の確認 → 内容の送信と `commit` → ローカルの削除、移動、作成、取得 → パスごとに記録。どこで止まっても、次の回がディスクの状態から続ける。

同期フォルダの中の `.pino-sync/`:

| 場所 | 内容 |
| --- | --- |
| `folder.json` | 印（同期フォルダの ID）。追加時に 1 回だけ作る。無い・違う場合は何もしない |
| `tmp/` | 受信中のファイル |
| `aside/<ハッシュ>/` | 置き換えと削除の途中のファイル。中断した場合は次の回で戻す |
| `trash/` | 同期で消したファイル（7 日間） |

状態の DB（SQLite）は、同期フォルダの外に置く。失っても、両方の内容を残してそろえ直す。

### 内容を失わないための約束

- ローカルのファイルを消すのは、サーバーの削除の記録がある場合のみ。
- 前回そろえた記録が無いパスは、削除にしない。
- 走査できなかったパス、除外、リンク、使えない名前は、削除にしない。
- ファイルは直接消さず、上書きもしない。`aside` に移して内容を確認し、予定と違えば戻す。新しい内容は、何も無い場所にのみ置く。
- 編集と削除が重なった場合は、編集を残す。
- ファイルとフォルダが同じ名前になった場合は、ローカルの方を `名前 (デバイス 月-日 時.分)` に改名して、両方を残す。

### アプリから使う

| 操作 | 関数 |
| --- | --- |
| 追加の確認 | `check_new_root`（入れ子など）、`preview`（件数、同期できないファイル） |
| 追加・再開 | `Engine::add`・`Engine::open`（`Remote` は `HttpRemote::new`） |
| 一時停止・解除 | `set_paused`・`remove` |
| 大量の変化 | `pending_confirmation`・`approve`（反映）・`revert`（元に戻す） |
| 競合 | `conflicts`・`resolve_conflict` |
| 版 | `Remote::versions`・`Remote::restore` |

`SyncReport::status`: `UpToDate`（最新）、`Syncing`（残りがある）、`Paused`、`NeedsConfirm`（確認が必要）、`Offline`、`FolderMissing`・`RemoteFolderMissing`（フォルダが見つかりません）、`DiskFull`（空き容量不足）、`Failed`。競合は `conflicts`（その回の開始時の件数）と `new_conflicts`、同期できないファイルは `problems`。

いつ同期するかは、エンジンの外で決める。`Runner` は別スレッドでエンジンを動かし、`Triggers`（定期の間隔、ファイルの監視）はいつでも変えられる。`sync_now` で 1 回実行し、`set_paused` は `run` から呼ぶ。`Triggers::default()` は、指示があるまで何もしない。監視がある場合、残りのある回の後は間隔を延ばしながら（最長 5 分）再試行する。接続できない回などは、次のきっかけまで待つので、アプリは定期の間隔も指定する。

`HttpRemote` は同期の（blocking の）クライアントを使う。非同期のランタイムの中では作らない・呼ばない。

### 制限

- `commit` は 1 回の同期で 1 件（`MAX_COMMIT_BYTES`、32 MiB）。1 回の変化が約 10 万件を超えるフォルダには、分割が必要。
- 転送は、途中から再開できない。
- Android では未確認（ビルドもしていない）。

## 試験

`crates/sync-core/tests` が、`testing` の試験を、メモリー上のサーバー（HTTP 経由）に向けて実行する。CI は `sync`（Linux・Windows）。乱数の操作は、失敗すると種を表示する（`PINOHUB_SYNC_SEED` で再現。時刻で決まる部分は同じにならない場合がある）。

| 失う場合 | 試験（`testing::scenarios`） |
| --- | --- |
| 大量の削除・書き換え | `half_deleted_stops_and_can_be_undone`、`half_deleted_can_be_applied`、`incoming_deletions_can_be_refused`、`confirmation_covers_only_what_was_shown` |
| 空のフォルダ、ディスクが無い | `folder_gone_or_emptied_stops` |
| サーバーの保存先が無い | `storage_gone_stops` |
| 同時の編集 | `offline_edits_keep_both`、`offline_edits_latest_wins`、`conflicts_can_be_resolved` |
| 反映の直前の編集 | `edits_during_a_cycle_are_kept` |
| 途中で停止 | `killed_at_every_step`（各手順でプロセスを終了する） |
| 状態の DB を失う | `lost_state_deletes_nothing` |
| サーバーの DB が戻る | `server_rollback_deletes_nothing` |
| 名前 | `unusable_names_are_listed` |
| 初回の追加 | `first_sync_of_different_folders` |
| 容量不足 | `no_space` |
| 書き込み中 | `file_being_written` |
| 共有の上書き | `share_overwrite_keeps_the_previous` |
| 時計のずれ | `clocks_do_not_matter` |
| リンク | `links_are_not_followed` |
| 不正なパス | `bad_paths_are_refused` |
| 全体 | `random_operations`（1,000 回） |

### 実サーバーで同じ試験を実行する

pino-works-server の試験で `testing::TestServer` を実装して、`sync_scenarios!` を使う。

```toml
[dev-dependencies]
pinohub-sync-core = { git = "https://github.com/3pino/pinohub", tag = "v…", features = ["test-support"] }
```

```rust
pinohub_sync_core::sync_scenarios!(RealServer::start()); // Arc<dyn TestServer>
```

- `remote` は、起動したサーバーに向けた `HttpRemote` を返す。サーバーは、試験のスレッドとは別のランタイムで動かす。
- `share_write`・`share_delete` は、索引に入れ終わってから戻る。
- `snapshot`・`restore` は DB のみを写して戻す。`set_storage` は保存先の印を外す・戻す。
