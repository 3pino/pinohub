# Pinohub Sync（フォルダの同期）

最終更新: v0.3.19-beta.1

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

### プロトコルの版

- デバイスは、すべての要求に `x-pino-sync-protocol: 1`（`api::PROTOCOL_VERSION`）を付ける。サーバーは、無い要求と違う版の要求を 426 `upgrade_required` で拒否し、何も適用しない。サーバーの公開の最初から確認する。
- 版を上げるのは、古い側が誤った動作をする変更の場合のみ。
- 応答の列挙型に値を足す変更では、版を上げない。知らない値は `Unknown` として読む。デバイスは、知らない種類のエントリーを同期せず、知らないフォルダの状態では同期全体を止め、知らない操作の結果は次の回で比べ直す。
- 要求の列挙型に知らない値がある場合（競合の扱いを含む）は、400 `bad_request`。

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
| `GET /folders/{id}/versions?path=&before=` | → `VersionList`（新しい順） |
| `POST /folders/{id}/restore` | `RestoreRequest` → `Entry` |
| `POST /folders/{id}/pending` | `PendingRequest` → 204 |
| `GET /share?path=` | → `ShareSummary`（登録せずに、共有のフォルダの件数） |

エラーは `{ "code", "message" }`。デバイスは `code` で区別する（`api::code`）。

| ステータス | `code` | 意味 |
| --- | --- | --- |
| 404 | `folder_not_found` | 登録されていない |
| 404 | `not_found` | 内容、競合、版が無い |
| 409 | `folder_missing` | 共有の中の場所にフォルダが無い |
| 409 | `folder_overlap` | 同期フォルダを含むか、その中にある |
| 409 | `stale` | 見ていた版が今の版ではない。共有に、索引に入っていない内容がある |
| 409 | `name_taken` | `resolve`・`restore` で、大文字小文字のみ違う名前がある |
| 426 | `upgrade_required` | プロトコルの版が違う |
| 400 | `bad_request` | 除外の書式など |
| 422 | `hash_mismatch` | 受け取った内容がハッシュか長さと合わない |
| 503 | `storage_unavailable` | 共有の保存先の印が無い・違う |
| 507 | `insufficient_storage` | 空き容量が下限より少ない |

`commit` の中の操作を拒否する場合は、HTTP のエラーではなく、その操作の結果を `rejected`（`code` は `invalid_path`・`name_taken`・`excluded`）にする。

サーバーの内部の理由（容量、権限など）で反映できない操作は、`stale` ではなく `failed` にする。`reason` は `no_space`・`permission`・`other`、`message` はログ用。そのパスは何も変えない。`stale` は、索引か共有が操作の前提と違う場合のみ。

## サーバーの仕事

### 同期フォルダ

- パスは `public/` からの相対で、`path::check_path` を通るものに限る（`public/` 全体は指定できない）。同期フォルダの入れ子は `folder_overlap`。登録済みのパスは、そのフォルダを返す。
- フォルダが共有に無ければ作る。あるファイルは、応答の前に索引へ入れる。作るのは登録の時だけで、登録後に無くなった場合は、作り直さず `folder_missing` を返す。
- 解除は索引から外すだけで、ファイルは残す。
- ID は再利用しない。解除の後も、DB を古いコピーに戻した後も、別のフォルダに同じ ID を付けない（乱数を含める）。

### 共有のフォルダの件数

`GET /share?path=` は、登録せず、何も作らず、何も変えない。`path` は `path::check_path` を通るものに限る（通らなければ 400 `invalid_path`）。

- `exists`: フォルダが共有にあるか。無ければ `files`・`bytes` は 0。
- `files`・`bytes`: 同期の対象になるファイル。除外の初期値、使えない名前、シンボリックリンク、特殊なファイルは数えない。
- `folder`: 登録済みの場合は `FolderInfo`（設定を含む）。件数は索引の値でよい。

### 索引と変更の一覧

- パスごとに、今のエントリーを 1 件持つ。**削除の記録は消さない。** 記録が無いパスを、デバイスは削除と扱わず送り直す。
- 変更 1 件ごとに、通し番号（同期フォルダごとに 1 ずつ増える）と新しい乱数を付ける。`version` は状態ごとに重ならない文字列。DB を古いコピーに戻した後も、戻る前の `version` と重ならないようにする（乱数を含める）。
- ファイルやフォルダを記録するときは、無い親フォルダを先に記録する。削除の記録やファイルの下に、今あるエントリーを置かない。
- `changes`: 応答の全体（フォルダの情報、変更、`head`）は、1 つのトランザクションで読む。`headSeq` と `headNonce` の組が自分の記録と合わなければ `reset: true`（変更は入れない）。合えば `seq > since` のエントリーを古い順に返す。1 回の件数は自由で、続きがあれば `more`。`next` は、続きがあれば最後の `seq`、無ければ `head.seq`。
- デバイスごとの `since` を記録する（段階 2 の版の整理と、通知の宛先に使う）。

### `commit`

操作は、同期フォルダのロック（と共有の書き込みのロック）の中で、順に 1 件ずつ適用する。1 件の失敗は、他の操作に影響しない。適用を始めたら、クライアントが切断しても、索引の記録まで終える（数万件の `commit` は、クライアントの時間切れより長くなることがある）。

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
| `put`・`mkdir`・`delete` | 共有が索引と違う（下） | `stale` |
| `mkdir` | `decide_mkdir` | `applied` か `stale` |
| `delete` | `decide_delete`（フォルダは空のときのみ） | `applied`（もう無い場合も）か `stale` |
| `archive` | 内容をパスの版に加える。今の版は変えない | `archived` |

- 原本は、一時ファイルに書いてから移動する。更新時刻は `modifiedMs`、実行の権限は `executable` にする。
- **競合の「最新を採用」**: `edited_ms` は、受け取った時刻から `editAgeMs` を引いたサーバーの時刻（無ければ「不明」）。共有への書き込みは `rules::edit_age(更新時刻, 前の版の at_ms, 今, 今)` で求める。不明な場合は、後から届いた方が今の版になる。
- `.obsidian/` の中は、「手動で選択」でも競合にしない（`decide_put` が扱う）。`base` がある `put` は今の版にする。`base` が無い `put` は、古いコピーの可能性があるので版に保管する（`superseded`）。

### 実行の権限

- `executable` は、**持ち主の実行のビット**（`mode & 0o100`）のみ。グループと他の利用者のビットは見ない（ACL があるファイルでは、グループのビットはマスクを表す）。
- `true` を書く場合は、読める利用者に実行を付ける。
- Windows は値を持たないので、元の版の値を引き継ぐ。
- **権限のみの違いは、競合にしない。** サーバーは、`base` の版の内容のハッシュを `rules::Incoming::base_hash` に渡す（その版が無ければ `None`）。`decide_put` は、次の順で扱う。内容が今の版と同じで、`base` が今の版でない `put` は `KeepInHistory`。`base` の版と今の版の内容が同じ（今の版は権限のみ変わった）場合は `Write`。`base` の版の内容のまま権限のみ変えた `put` は `KeepInHistory`。

### 索引に入っていない内容を失わない

SMB や他のアプリの書き込みは、索引に入るまで時間がかかる（書き込み中、閉じた後の 5 秒、開いたままの 10 分、監視の漏れは照合まで）。共有の書き込みのロックは、Samba の書き込みを止めない。

- `commit`・`resolve`・`restore` は、ファイルを置き換える前と削除する前に、共有のファイルを索引に入れた時の状態（大きさ、時刻、ファイル番号）と比べる。違う場合は、置き換えも削除もせず `stale` にする（先に版に保管してから進めてもよい）。
- 索引にファイルが無い場所に新しく置く場合は、何も無い場所にのみ置く。同じ名前のファイル、大文字小文字のみ違う名前、親の位置のファイルがあれば `stale`。
- フォルダの削除は、共有の中身が空の場合のみ。
- 同期フォルダ自体が無い場合は、作り直さず `folder_missing`。

### 保存の順序（`fsync`）

索引にある内容は、電源が切れても残るようにする。失われると、照合が削除や空の内容として全デバイスに伝える。

- `PUT content`: 内容のファイルと、その親フォルダを `fsync` してから 204 を返す。
- 原本を書く場合: 一時ファイルを `fsync` → 移動 → 親フォルダ（新しく作った場合は、その親も）を `fsync` → 索引に記録する。
- 削除の場合: 削除 → 親フォルダを `fsync` → 索引に記録する。
- 版に保管する内容も、索引が参照する前に `fsync` する。
- 索引の DB は、応答の前に変更が確定する設定にする（SQLite の WAL では `synchronous=FULL`）。

### 大量の変化

`rules::is_mass_change` に渡す数え方。

- `deleted`: 元の版が今の版のファイルと一致する `delete`。同じ内容の追加（今のファイルが無いパスへの `put`）と `rules::moved` で対にしたものは、数えない。
- `changed`: 元の版が今の版と一致し、内容が変わる `put`。
- `total`: 今のファイルの数。
- `empties`: 削除があり、`total + 追加の数 <= 削除の数`。
- `added`: 共有の変化のみ。`restore` で共有から削除する、新しいファイルの数。`commit` では 0。

共有への直接の書き込みで該当した場合は、索引に入れずに `FolderState::NeedsConfirm` にする。`token` は、その変化の内容ごとに変える。`pending` の `apply` で索引に入れ、`restore` で共有を索引の状態に戻す。**`restore` は、戻す前に、共有で変更・追加された内容をすべて版に保管する**（パスの版の一覧に、今の版ではないものとして入れる）。保管できない内容がある場合は、戻さない。

#### 共有の「元に戻す」と、追加されたファイル

確認待ちにした時点の追加と削除を DB に記録し（再起動後も使う）、その後の追加は変化に含めない。

- **確認を待つ間に追加されたファイルとフォルダ**（削除されたのと同じ名前を含む）: 件数と `token` に数えず、`restore` でも削除しない。`apply`・`restore` の時に索引に入れる。
- **確認待ちにした時点の変化に含まれる、新しいファイル**（別の名前で作られた暗号化ファイルなど）: `restore` で共有から削除する。件数を `added` で返し、画面に表示する。版に保管して削除として変更の一覧に入れるので、デバイスの「履歴」から戻せる。
- **`restore` の開始の後に書かれたファイル**: 戻すことも削除もせず、記録から外して新しい変化として判定する。想定と違う内容のファイルは、移動もしない（移動すると「書き込み直後」になり、読めなくなる）。

理由: 追加をすべて残すと、別の名前で作られた暗号化ファイルが共有に残り、他のデバイスにも配られる。追加をすべて削除すると、確認を待つ間に保存した作業が消える。確認が出た時点で分けると、件数を見て選んだものだけを削除できる。確認が出た後も書き続けるプログラムの新しいファイルは、残る。

### 版と競合

- 版の一覧には、削除（`content` なし）と、今の版にならなかった内容（競合、`superseded`、`archive`）も入れる。
- 版の一覧は、新しい順に分けて返す。1 回の件数はサーバーが決める。続きがあれば `next` を入れ、デバイスは `before=` にその値を付けて続きを取る。`next` は件数の位置ではなく版を指す値にする（版が増えても、抜けと重なりが無いように）。
- `restore`: `currentVersion` が今の版でなければ `stale`。指定した版の内容を今の版にする。
- `resolve`: `currentVersion`（見ていた今の版。削除されていれば無し）が違えば `stale`。`conflict` は競合の内容を今の版にする。`both` は `path::conflict_name(名前, 競合を送ったデバイス, "MM-DD HH.MM", n)` の空いている名前に置く。
- `restore` と `resolve` も、大文字小文字（と Unicode の正規化）のみ違う名前を作らない。`restore` と `conflict` は、そのパスが今は無く、違う表記の名前がパスか親にあれば `name_taken`。`both` は、親の表記が違う場合は `name_taken`（競合は残す）。空いている名前を探す回数には上限を付ける。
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

`Engine::sync_once`: フォルダと印の確認 → 中断の後始末 → 変更の取得 → 大文字小文字のみの改名の反映 → 残っている「元に戻す」の続き → ローカルの走査（削除がある場合は 2 回） → 3 者の比較 → 大量の変化の確認 → 内容の送信と `commit` → ローカルの削除、移動、作成、取得 → パスごとに記録。どこで止まっても、次の回がディスクの状態から続ける。ローカルを変える操作の前には、毎回、印を確認する。

サーバーが `failed` と答えたパスは、理由を `problems`（`ProblemKind::Server`）に入れ、次の回で送り直す。

中断（`Interrupt`）を指示すると、次のファイルの区切りで回を終える（`Status::Interrupted`）。指示を取り下げるまで、次の回もすぐに終わる。1 つのファイルの送受信と、`commit` の 1 回の要求は、途中で切らない。

同期フォルダの中の `.pino-sync/`:

| 場所 | 内容 |
| --- | --- |
| `folder.json` | 印（同期フォルダの ID）。追加時に 1 回だけ作る。無い・違う場合は何もしない |
| `tmp/` | 受信中のファイル |
| `aside/<ハッシュ>/` | 置き換えと削除の途中のファイル。中断した場合は次の回で戻す |
| `renaming/<深さ>/` | 大文字小文字のみの改名の途中（両方の名前を同じと扱うファイルシステム）。中断した場合は次の回で戻す |
| `trash/` | 同期で消したファイル（7 日間） |

状態の DB（SQLite）は、同期フォルダの外に置く。失っても、両方の内容を残してそろえ直す。

### 内容を失わないための約束

- ローカルのファイルを消すのは、サーバーの削除の記録がある場合のみ。
- 前回そろえた記録が無いパスは、削除にしない。
- 走査できなかったパス、除外、リンク、使えない名前は、削除にしない。
- ファイルは直接消さず、上書きもしない。`aside` に移して内容を確認し、予定と違えば戻す。新しい内容は、何も無い場所にのみ置く。
- 編集と削除が重なった場合は、編集を残す。
- ファイルとフォルダが同じ名前になった場合は、ローカルの方を `名前 (デバイス 月-日 時.分)` に改名して、両方を残す。
- 置き換えたファイルは、前の権限を引き継ぐ（実行の権限は内容に合わせる）。
- 同期フォルダの中の、別のファイルシステムをマウントした場所は同期せず、`problems` に入れる（外れた時に、空のフォルダを削除と扱わないため）。

### サーバーが戻った場合、初回の場合

- `reset` を受けたら、前回そろえた記録を捨てて両方を合わせ直し、**ローカルのファイルを置き換える変化は、1 件でも確認を出す**（`MassChange::rolled_back`）。合わせ直しが終わるまで続ける。
- 前回そろえた記録が無いデバイス（初回、状態の DB を失った後）は、「最新を採用」で内容が違う場合、`put` ではなく `archive` を送り、今の版を受け取る。
- 大量の変化には、記録が無いパスの置き換え（どちらかの内容が今の版ではなくなる）も数える。
- 追加の直後（と状態の DB を失った後）の確認は、`MassChange::joining` が真。どちら側の変更でもないので、「反映」は共有の内容に、「元に戻す」はこのデバイスの内容にする操作として扱う。どちらも、置き換わる内容は競合か版に残る。

### 「元に戻す」

対象を状態の DB に書いてから始める。終わっていないパスは、送りも受けもしない。接続が切れる・アプリが終了する場合は、次の回が続きを実行する（終わっていない間は `undo_waits` が真）。

- 自分の変化を戻す: 今の内容を `archive` で版に残し、前回そろえた内容を受け取る。**確認で表示した内容と今の内容が違うファイルは、戻さずに新しい変更として扱う。** 削除を戻す前に同じパスにファイルを作った場合も同じ。変更の後に削除した場合は、内容を残す側に倒してサーバーのファイルを受け取る。
- 届いた変化を戻す: このデバイスの内容を `put` で今の版にする。確認を出した後に他のデバイスが変えたパスは、上書きしない（「手動で選択」は競合、「最新を採用」は版に保管）。

### アプリから使う

| 操作 | 関数 |
| --- | --- |
| 追加の確認 | `check_new_root`（入れ子など）、`preview`（件数、内容が違うパス、片方のみの件数、同期できないファイル） |
| 追加・再開 | `Engine::add`・`Engine::open`（`Remote` は `HttpRemote::new`） |
| 一時停止・解除 | `set_paused`・`remove` |
| 実行中の回の中断 | `interrupt_handle`。`Runner` は `interrupt_then`（中断してから実行）・`stop` |
| 大量の変化 | `pending_confirmation`・`pending_paths`（対象のパスと、削除かどうか。共有の側は件数のみ）・`approve`（反映）・`revert`（元に戻す）・`undo_waits`（「元に戻す」が終わっていない） |
| 競合 | `conflicts`・`resolve_conflict` |
| 版 | `Remote::versions`（すべて）・`versions_page`（1 ページ）・`restore` |

`SyncReport::status`: `UpToDate`（最新）、`Syncing`（残りがある）、`Interrupted`（中断した）、`Paused`、`NeedsConfirm`（確認が必要）、`Offline`、`FolderMissing`・`RemoteFolderMissing`（フォルダが見つかりません）、`DiskFull`（空き容量不足）、`UpgradeRequired`（アプリかサーバーの更新が必要）、`Failed`。競合は `conflicts`（その回の開始時の件数）と `new_conflicts`、同期できないファイルは `problems`。

いつ同期するかは、エンジンの外で決める。`Runner` は別スレッドでエンジンを動かし、`Triggers`（定期の間隔、ファイルの監視）はいつでも変えられる。`sync_now` で 1 回実行し、`set_paused` は `run` から呼ぶ。監視を作れなかった場合は `watch_failed` で分かる。`Triggers::default()` は、指示があるまで何もしない。監視は、除外の初期値に当たる変化を無視し、作れなかった場合は次の回の前に作り直す。監視がある場合、残りのある回の後は間隔を延ばしながら（最長 5 分）再試行する。接続できない回などは、次のきっかけまで待つので、アプリは定期の間隔も指定する。

`HttpRemote` は同期の（blocking の）クライアントを使う。非同期のランタイムの中では作らない・呼ばない。

### PC の Pinohub

`app/src-tauri/src/sync/`（Windows・Linux。画面は `app/src/components/sync/`、ベータ）。同期フォルダが無い間は何も動かしません。

| ファイル | 役割 |
| --- | --- |
| `host.rs` | フォルダごとの `Runner`。追加、解除、一時停止、大量の変化、競合、履歴 |
| `remote.rs` | 要求ごとに、今のサーバーのアドレスと経路で `HttpRemote` を作ります |
| `store.rs` | `local/sync/` の読み書き（[data.md](data.md)） |
| `view.rs`・`news.rs` | 画面に出す状態と、通知すること |
| `mod.rs` | コマンド、トレイ、通知、push、接続、更新と終了 |

- **きっかけ**: 起動時、ファイルの監視（3 秒変化が無い後）、10 分ごと、サーバーの push、接続し直した時とアドレスの変更、スリープからの復帰、「今すぐ同期」。
- **中断**: 一時停止と解除は、実行中の回をファイルの区切りで終えます。終わるまでは「停止処理中」です。
- **終了と更新**: 実行中の回をファイルの区切りで終え、最長 5 秒待ちます。途中で終了しても、次の回が続けます。更新で終了しなかった場合は、90 秒後に再開します。
- **「元に戻す」**: 終わらなかった場合は、完了まで「元に戻す処理中」を出します。
- **追加の直後の確認**: 内容が違うファイルが多い場合は、「共有の内容にする」か「このデバイスの内容にする」を選択します。
- **最終同期**: 残りの無かった回のみで更新します。失敗が続くフォルダは、1 日後に未同期になります。書き込みが続くファイルがある場合も同じです。
- **サーバーが未対応**: 同期の API が空の 404 の場合は「サーバーが未対応です」を出します。
- **サーバーの切り替え**: フォルダは追加したサーバーを記録します。別のサーバーに共有のフォルダが無い場合は「サーバーが変更されました」を出し、何も変えません。
- **気付くための表示**: ナビの数字（競合、確認待ち、停止したフォルダ）、トレイの点、通知（1 回）。1 日以上同期していないフォルダも含めます（再開とスリープ復帰の直後は除く）。
- **追加できない場所**: ドライブ全体、ホームとその外側、Pinohub と 3pino Works のフォルダ（以前の設定フォルダを含む）とその外側、同期中のフォルダの内側と外側。画面からは、選択画面が返したフォルダのみを受け付けます。
- **他の同期ツール**: Syncthing・Dropbox・Nextcloud・Resilio Sync の印のファイルと OneDrive のフォルダを見つけた場合は、追加の画面で警告します。
- **開発者 CLI**: `3pino-works dev pinohub sync`（[dev-cli.md](../docs/dev-cli.md)）。
- **診断ログ**: 状態と件数のみで、ファイル名とパスは入れません。

試験は `src/sync/tests.rs`。`testing` のメモリー上のサーバーと一時フォルダで、追加から解除、2 台の競合、大量の変化、再起動、サーバーの切り替えを試験します。

### 制限

- `commit` は 1 回の同期で 1 件（`MAX_COMMIT_BYTES`、32 MiB）。1 回の変化が約 10 万件を超えるフォルダには、分割が必要。
- 転送は、途中から再開できない。
- Android では未確認（ビルドもしていない）。

## 試験

`crates/sync-core/tests` が、`testing` の試験を、メモリー上のサーバー（HTTP 経由）に向けて実行する。CI は `sync`（Linux・Windows）。乱数の操作は 5 つの種で実行し、失敗すると種を表示する（`PINOHUB_SYNC_SEED` でその種だけを再現。時刻で決まる部分は同じにならない場合がある）。

| 失う場合 | 試験（`testing::scenarios`） |
| --- | --- |
| 大量の削除・書き換え | `half_deleted_stops_and_can_be_undone`、`half_deleted_can_be_applied`、`incoming_deletions_can_be_refused`、`confirmation_covers_only_what_was_shown` |
| 「元に戻す」の中断、後の編集 | `interrupted_undo_is_finished`、`undo_keeps_later_edits`、`undo_leaves_later_edits` |
| 実行中の回の中断 | `cycles_end_between_files` |
| サーバーの内部のエラー | `server_failures_have_a_reason` |
| 版の一覧の分割 | `versions_come_in_pages`、`tests/http.rs` |
| 登録前の件数、追加の確認 | `share_is_counted_without_registering`、`preview_tells_the_differences`、`joining_is_told_apart` |
| 共有の大量の書き換え | `share_changes_can_be_undone` |
| 索引に入る前の共有の書き込み | `unread_share_writes_are_kept` |
| 空のフォルダ、ディスクが無い | `folder_gone_or_emptied_stops` |
| サーバーの保存先が無い | `storage_gone_stops` |
| 同時の編集 | `offline_edits_keep_both`、`offline_edits_latest_wins`、`conflicts_can_be_resolved` |
| 反映の直前の編集 | `edits_during_a_cycle_are_kept` |
| 途中で停止 | `killed_at_every_step`（各手順でプロセスを終了する）、`leftovers_do_not_stop_sync` |
| 要求と応答が届かない | `lost_requests_and_answers` |
| 同期中にフォルダが空になる | `folder_emptied_during_a_cycle` |
| 状態の DB を失う | `lost_state_deletes_nothing` |
| サーバーの DB が戻る | `server_rollback_deletes_nothing` |
| 名前 | `unusable_names_are_listed`、`case_renames_meet_edits`、`choices_keep_names_apart` |
| 初回の追加 | `first_sync_of_different_folders`、`old_copies_do_not_win` |
| 権限 | `permissions_are_kept`、`permission_alone_makes_no_conflict` |
| 容量不足 | `no_space` |
| 書き込み中 | `file_being_written` |
| 共有の上書き | `share_overwrite_keeps_the_previous` |
| 時計のずれ | `clocks_do_not_matter` |
| リンク | `links_are_not_followed` |
| 不正なパス | `bad_paths_are_refused` |
| 全体 | `random_operations`（種ごとに 1,000 回） |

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
- `share_write_unnoticed` は、共有に書くだけで、索引に入れない（`share_notice` まで、サーバーは気付いていない）。
- `share_notice` は、共有を読んで索引に入れてから戻る（照合を 1 回実行する）。大量の変化は、確認待ちにする。
- `snapshot`・`restore` は DB のみを写して戻す。`set_storage` は保存先の印を外す・戻す。
