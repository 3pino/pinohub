# Pinohub Sync（フォルダの同期）

最終更新: v0.3.28

サーバーを中心に、指定したフォルダをデバイス間で同じ内容に保つ。サーバーの原本は共有の `public/` の中の普通のファイルで、SMB でも同じものが見える。このリポジトリにあるのは、サーバーと共通の型と規則、デバイスのエンジン、アプリの画面。サーバーは pino-works-server。

| クレート | 内容 |
| --- | --- |
| `crates/sync-protocol`（MIT） | API の型（`api`・型）、名前の規則（`path`）、除外（`exclude`）、内容のハッシュ（`hash`）、サーバーとデバイスで同じにする判定（`rules`・`history`） |
| `crates/sync-core`（MIT） | デバイスのエンジン。Tauri に依存しない。`http` は実サーバーのクライアント、`test-support` はメモリー上のサーバーと通しの試験 |
| `crates/sync-ipc` | 起動中の Pinohub と `3pino-works sync` の間の要求の型と通信 |

型の定義が正。下は、型だけでは分からない約束を書く。

## 用語

- **同期フォルダ**: `public/` の中の 1 つのフォルダ。ID と設定（競合の扱い、対象外の一覧）を持つ。設定は全デバイスで同じ。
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

### 対象外の条件に対応する版

- デバイスは、すべての要求に `x-pino-sync-conditions: 1`（`api::CONDITIONS_HEADER`）を付ける。
- 対象外の一覧に条件があるフォルダ（`exclude::has_conditions`）は、これが無い `PATCH /folders/{id}` と `/folders/{id}/…` を 426 `upgrade_required` で拒否する。`GET /folders` と `DELETE` は拒否しない。条件の無いフォルダは、前の版のアプリも同期できる。
- `FolderInfo.conditions`: サーバーが条件に対応している。`false` のサーバーには、条件のある一覧を書かない。
- `Device.outdated`: そのデバイスの最後の報告に、上のヘッダーが無い。
- `UpdateFolder.base`: 読んだ時の一覧。今の一覧と違えば `stale` にして、何も書かない。
- 要求の列挙型に知らない値がある場合（競合の扱いを含む）は、400 `bad_request`。

| メソッドとパス | 本文 → 応答 |
| --- | --- |
| `GET /folders` | → `FolderList`（`removed` は、全デバイスで解除した同期フォルダの ID） |
| `POST /folders` | `CreateFolder` → `FolderInfo` |
| `PATCH /folders/{id}` | `UpdateFolder` → `FolderInfo` |
| `DELETE /folders/{id}` | → 204 |
| `GET /folders/{id}/changes?since=&headSeq=&headNonce=` | → `ChangesResponse` |
| `POST /folders/{id}/content/missing` | `MissingRequest` → `MissingResponse` |
| `PUT /folders/{id}/content/{hash}` | 内容（`Content-Length` あり） → 204 |
| `GET /folders/{id}/content/{hash}` | → 内容 |
| `POST /folders/{id}/commit` | `CommitRequest` → `CommitResponse` |
| `GET /folders/{id}/journal?path=&from=&last=` | → 学習履歴の `from` 以降の行。開始位置は応答の `x-pino-journal-from`（「アプリの設定」のみ） |
| `POST /folders/{id}/journal?path=&from=&last=` | 増えた行 → `GET` と同じ（追加後）。本文は `MAX_COMMIT_BYTES` 以下 |
| `GET /folders/{id}/conflicts` | → `ConflictList`（各競合の `current` は今のエントリー） |
| `POST /folders/{id}/conflicts/{conflict}/resolve` | `ResolveRequest` → 204 |
| `GET /folders/{id}/versions?path=&before=` | → `VersionList`（新しい順） |
| `POST /folders/{id}/restore` | `RestoreRequest` → `Entry` |
| `POST /folders/{id}/pending` | `PendingRequest` → 204 |
| `GET /folders/{id}/history?before=` | → `ChangeList`（新しい順） |
| `GET /folders/{id}/history/{change}?after=` | → `ChangeDetail`（パスの順） |
| `POST /folders/{id}/history/{change}/revert` | `RevertRequest` → `RevertResponse` |
| `PUT /folders/{id}/devices/me` | `DeviceReport` → 204 |
| `DELETE /folders/{id}/devices/me` | → 204 |
| `GET /share?path=` | → `ShareSummary`（登録せずに、共有のフォルダの件数） |
| `GET /share/entries?path=` | → `ShareEntries`（共有のフォルダの中身） |

エラーは `{ "code", "message" }`。デバイスは `code` で区別する（`api::code`）。

| ステータス | `code` | 意味 |
| --- | --- | --- |
| 404 | `folder_not_found` | 登録されていない |
| 404 | `not_found` | 内容、競合、版が無い |
| 409 | `folder_missing` | 共有の中の場所にフォルダが無い |
| 409 | `folder_overlap` | 同期フォルダを含むか、その中にある |
| 409 | `stale` | 見ていた版が今の版ではない。共有に、索引に入っていない内容がある |
| 409 | `name_taken` | `resolve`・`restore` で、大文字小文字のみ違う名前がある |
| 426 | `upgrade_required` | プロトコルの版が違う。条件のあるフォルダへの、条件の前の版のアプリの要求 |
| 400 | `bad_request` | 除外の書式など |
| 422 | `hash_mismatch` | 受け取った内容がハッシュか長さと合わない |
| 503 | `storage_unavailable` | 共有の保存先の印が無い・違う |
| 507 | `insufficient_storage` | 空き容量が下限より少ない |

追加した API が無い古いサーバーは、本文の `code` が空の 404 を返す。デバイスは「サーバーが未対応です」を出す。

`commit` の中の操作を拒否する場合は、HTTP のエラーではなく、その操作の結果を `rejected`（`code` は `invalid_path`・`name_taken`・`excluded`）にする。

サーバーの内部の理由（容量、権限など）で反映できない操作は、`stale` ではなく `failed` にする。`reason` は `no_space`・`permission`・`other`、`message` はログ用。そのパスは何も変えない。`stale` は、索引か共有が操作の前提と違う場合のみ。

## サーバーの仕事

### 同期フォルダ

- パスは `public/` からの相対で、`path::check_path` を通るものに限る（`public/` 全体は指定できない）。同期フォルダの入れ子は `folder_overlap`。登録済みのパスは、そのフォルダを返す。
- フォルダが共有に無ければ作る。あるファイルは、応答の前に索引へ入れる。作るのは登録の時だけで、登録後に無くなった場合は、作り直さず `folder_missing` を返す。
- 解除は索引から外すだけで、ファイルは残す。解除した ID は `FolderList.removed` で返す。
- ID は再利用しない。解除の後も、DB を古いコピーに戻した後も、別のフォルダに同じ ID を付けない（乱数を含める）。

### 共有のフォルダの件数

`GET /share?path=` は、登録せず、何も作らず、何も変えない。`path` は `path::check_path` を通るものに限る（通らなければ 400 `invalid_path`）。

- `exists`: フォルダが共有にあるか。無ければ `files`・`bytes` は 0。
- `files`・`bytes`: 同期の対象になるファイル。除外の初期値、使えない名前、シンボリックリンク、特殊なファイルは数えない。
- `folder`: 登録済みの場合は `FolderInfo`（設定を含む）。件数は索引の値でよい。

`GET /share/entries?path=` は、フォルダの直下を返す（`path` が空なら `public/`）。名前が使えないもの、シンボリックリンク、特殊なファイル、`.pino-sync` は返さない。フォルダを先にする。

### 索引と変更の一覧

- パスごとに、今のエントリーを 1 件持つ。**削除の記録は消さない。** 記録が無いパスを、デバイスは削除と扱わず送り直す。
- 変更 1 件ごとに、通し番号（同期フォルダごとに 1 ずつ増える）と新しい乱数を付ける。`version` は状態ごとに重ならない文字列。DB を古いコピーに戻した後も、戻る前の `version` と重ならないようにする（乱数を含める）。
- ファイルやフォルダを記録するときは、無い親フォルダを先に記録する。削除の記録やファイルの下に、今あるエントリーを置かない。
- `changes`: 応答の全体（フォルダの情報、変更、`head`）は、1 つのトランザクションで読む。`headSeq` と `headNonce` の組が自分の記録と合わなければ `reset: true`（変更は入れない）。合えば `seq > since` のエントリーを古い順に返す。1 回の件数は自由で、続きがあれば `more`。`next` は、続きがあれば最後の `seq`、無ければ `head.seq`。
- デバイスごとの `since` を記録する（段階 2 の版の整理と、通知の宛先に使う）。

### `commit`

操作は、同期フォルダのロック（と共有の書き込みのロック）の中で、順に 1 件ずつ適用する。1 件の失敗は、他の操作に影響しない。適用を始めたら、クライアントが切断しても、索引の記録まで終える（数万件の `commit` は、クライアントの時間切れより長くなることがある）。

1. 同期フォルダが空になるかを判定する（下）。該当して `allowMassChange` が無ければ、何も適用せず `refused` を返す。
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

- 原本は、一時ファイルに書いてから移動する。更新時刻は `modifiedMs`、実行の権限は `executable` にする。`mode` は記録するのみ（[ファイルの権限](#ファイルの権限)）。
- **競合の「最新を採用」**: `edited_ms` は、受け取った時刻から `editAgeMs` を引いたサーバーの時刻（無ければ「不明」）。共有への書き込みは `rules::edit_age(更新時刻, 前の版の at_ms, 今, 今)` で求める。不明な場合は、後から届いた方が今の版になる。
- `.obsidian/` の中は、「手動で選択」でも競合にしない（`decide_put` が扱う）。`base` がある `put` は今の版にする。`base` が無い `put` は、古いコピーの可能性があるので版に保管する（`superseded`）。

### ファイルの権限

ファイルの rwx の 9 ビットを同期する。フォルダの権限、所有者、ACL、拡張属性、setuid などは同期しない。「アプリの設定」は対象外。

- `mode` は `mode & 0o777` に持ち主の r を足した値（`rules::synced_mode`）。読めないファイルは、次の回に中身を確認できないため。
- `executable` は、**持ち主の実行のビット**（`mode & 0o100`）。ACL があるファイルでは、グループのビットはマスクを表す。`mode` の無い版は、これのみを持つ。`true` を付ける場合は、読める利用者に実行を付ける（`rules::with_execute`）。
- `mode` は省略できる（`Content`・`NewContent`・デバイスの `base`）。プロトコルの版は変えない。

**デバイス**（`sync-core` の `permissions`）:

- 中身と分けて、`base`・このデバイス・サーバーの 3 つを比べる。このデバイスで変えたビットはその値、他はサーバーの値にする。**権限では競合が起きない。** 中身を受け取るときも、このデバイスで変えたビットを重ね、次の回で送る。
- `mode` を送るのは、サーバーに無いファイル、サーバーに `mode` があるファイル、このデバイスで権限を変えたファイル。他は送らない。
- `mode` の無い `base`（この版より前の記録）は、実行の権限のみを比べる。サーバーにも `mode` が無いファイルは、r・w の違いをそのままにする。
- 記録するのは、付けた後にファイルが示す値。ドライブが保たなかったビットは、変更として送らない。サーバーが変わるまで、付け直さない。
- 参加時（`base` が無い）に中身が同じで、実行の権限がどちらかにあれば、付けて送る。
- 権限を持たないデバイス（Windows、Android）と、権限を保てないドライブ（FAT など。`.pino-sync/tmp` の一時ファイルで毎回確認する）は、`mode` を送らず、使わない。実行の権限は元の版の値を引き継ぐ。名前の変更と移動は、同じ回に消える同じ内容のファイルの値を引き継ぐ。Android の共有ストレージと SD カードは、権限を読み書きしない（`EngineConfig::permissions`）。

**サーバー**（`rules::written`、`rules::decide_put`）:

- `mode` の無い要求は、今の値を保ち、実行の権限のみを合わせる。古い版を元にした要求は、元の版から変えたビットのみを今の値に重ねる。
- 共有のファイルには実行の権限のみを付ける。r・w を付けると、SMB の利用者が読めなくなることがある。共有の r・w は、変更として読まない。
- 共有のファイルが別のファイルに置き換わった場合（書き直して名前を変えるアプリ）は、前の実行の権限を引き継ぐ。同じファイルの `chmod` は伝える。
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

### 確認待ち

止めるのは、**同期フォルダ全体が空になる変化のみ**（`rules::empties`）。削除と書き換えは、件数と割合で止めない。

- `empties`: 削除があり、`total + 追加の数 <= 削除の数`。`total` は今のファイルの数。
- `MassCounts` の `deleted`: 元の版が今の版のファイルと一致する `delete`。同じ内容の追加（今のファイルが無いパスへの `put`）と `rules::moves` で対にしたものは、数えない。
- `changed`: 元の版が今の版と一致し、内容が変わる `put`。
- `added`: 共有の変化のみ。`restore` で共有から削除する、新しいファイルの数。`commit` では 0。

共有への直接の書き込みで該当した場合は、索引に入れずに `FolderState::NeedsConfirm` にする。`token` は、その変化の内容ごとに変える。`pending` の `apply` で索引に入れ、`restore` で共有を索引の状態に戻す。**`restore` は、戻す前に、共有で変更・追加された内容をすべて版に保管する**（パスの版の一覧に、今の版ではないものとして入れる）。保管できない内容がある場合は、戻さない。

#### 共有の「元に戻す」と、追加されたファイル

確認待ちにした時点の追加と削除を DB に記録し（再起動後も使う）、その後の追加は変化に含めない。確認待ちになる時点の変化に、新しいファイルは無い（あれば、フォルダは空にならない）。

- **確認を待つ間に追加されたファイルとフォルダ**（削除されたのと同じ名前を含む）: 件数と `token` に数えず、`restore` でも削除しない。`apply`・`restore` の時に索引に入れる。
- **`restore` の開始の後に書かれたファイル**: 戻すことも削除もせず、記録から外して新しい変化として判定する。想定と違う内容のファイルは、移動もしない（移動すると「書き込み直後」になり、読めなくなる）。

### 履歴

判定は `history` を使う。

- 1 件（`Change`）は、パスごとに、前の状態、後の状態、その間の版を持つ。
- **デバイスの変更をまとめる条件は、同じデバイスであることと、直前の 1 件の最後の変更から 5 分以内であること。** 間に他のデバイスか共有の変更があれば、新しい 1 件（`history::appends`）。ファイルと操作の種類は問わない。
- 共有の変更は、直前の共有の 1 件から 1 分以内のみ追記する。競合の選択、版の復元、戻す操作は、毎回 1 件。取り消した 1 件には追記しない。
- まとめた中で置き換わった版も、版の一覧に残す。
- 1 件の中で追加して削除したパスは、削除として一覧に出す。内容が別の名前に移った場合は出さない。
- 移動は、削除と追加の内容が同じ組（`rules::moves`）。
- 更新前の変更は、1 件にまとめない。

戻す操作（`history::plan`）は、新しい 1 件になる。`preview` は件数のみ返して、何も変えない。

| `mode` | 対象 | 後で変わったファイル |
| --- | --- | --- |
| `undo`（取り消し） | その 1 件のすべて | 残して `skipped` に数える |
| `point`（この時点を復元） | その 1 件より後のすべて | 戻す |
| `file`（復元） | その 1 件の中の 1 ファイル | 戻す |

- フォルダの対象外のパスは、どの `mode` でも変えず、件数にも入れない。
- 応答の `removed` は、内容がどのパスにも残らずに消えるファイルの数。`later` は、`file` のファイルがその 1 件の後で変わっている場合に 1。
- 索引に入っていない内容があるパスは、変えずに `failed` に数える。

#### 履歴の無い変更

古いサーバー（v0.3.17）が記録した変更は、どの 1 件にも入らない。サーバーは、記録し終えた位置（`folders.history_seq`）より `seq` が進んでいることで、これを見分ける。

- その前の 1 件は `gapAfter` にして、`point` を受け付けない。
- その前の 1 件には追記しない。

### デバイス

- デバイスは、`PUT devices/me` で、名前、スマホかタブレットか（`mobile`）、反映し終えた位置（`seq`）、同期中か、一時停止中かを伝える。解除の時は `DELETE`。
- `pending`: `seq` より後に変わったファイルの数。そのデバイスが同期で送ったものは数えない。
- 状態は `rules::device_status`。「同期中」は、10 分報告が無ければ使わない。
- `FolderInfo.devices` で返す。名前は、pinohub のデバイスの一覧にあれば、その名前を使う。

### 対象外

- 一覧はフォルダに 1 つで、全デバイス共通の `FolderSettings.ignore`。無ければ `DEFAULT_EXCLUDES` と `excludes` の和（`exclude::patterns`）。`.pino-sync` は常に対象外で、一覧に出さない。
- 行の前に、デバイスの条件を書ける（`android: videos/`）。構文と判定は [tauri-kit の conditions](https://github.com/3pino/tauri-kit/tree/main/crates/conditions)。条件の行は対象外を足すのみで、条件の無い行の対象外は戻せない。
- サーバーは条件を判定せず、条件の無い行のみを対象外にする。
- デバイス名は tailnet の名前（`EngineConfig::tailnet_name`。先頭の `pinohub-` は除いて比べる）。名前が分からない間は、`@` の条件の行をすべて対象外にする。知らない条件の行も対象外にする。
- `ignore` が無い `PATCH` は、一覧を変えない。`ignore` がある場合は、初期値に無い行を `excludes` にも入れる（`ignore` を知らないアプリ用）。
- **対象外にしても、どこからも削除しない。** 対象外になったパスは、デバイスが前回そろえた記録を外して、状態 DB の `excluded` に保管する。
- 対象に戻した場合、このデバイスのファイルが対象外にした時から変わっていなければ、共有の内容を受け取る。変わっていれば、通常の同期（共有も変わっていれば競合）。そろえた記録の無いファイルは、「最新を採用」でも共有の内容を残し、このデバイスの内容を版に保管する。共有に無いファイルは送る。
- サーバーの対象外のファイルがあるフォルダを、このデバイスで削除しても、サーバーのフォルダは残し、このデバイスには作り直さない。このデバイスが持ったことの無いファイルがサーバーにある場合は、フォルダごと受け取る。
- このデバイスの対象外のファイルがサーバーに残る場合は、フォルダが空になる扱いにしない。

#### このデバイスのみの指定

- 「このデバイス」の指定は、フォルダの一覧に書かず、デバイスが持つ（`Record.ignore`・`EngineConfig::ignore_here`）。他のデバイスと共有の相手は見られず、変えられない。
- 画面は、2 つを 1 つの一覧にする（`tree::joined`）。このデバイスの行は、最後の `this:` のまとまり。保存の時に分ける（`tree::parted`）。`this` は画面でのみ使える条件で、`not` や他の条件とは並べられない。
- 保存の途中は、前の行と後の行の両方を対象外にする（2 つの一覧の間を移る行が、どちらにも無い時を作らない）。同じフォルダの保存は 1 つずつ行う。サーバーが一覧を書かなかった失敗（4xx など）は前の行に戻し、もう 1 回同期する。
- 書けたか分からない失敗（接続の失敗、時間切れ、5xx など）では、前の行に戻さない。サーバーは切断の後も処理を続け、大きい `commit` を待って、時間切れの後に一覧を書くことがある。一覧を読み直して、書いたとおりなら成功にする。他は失敗にして、前の行と後の行の両方を「このデバイス」に残す（利用者が消せる）。
- 画面に出した後に別の保存が「このデバイス」の行を変えた場合、その画面からの保存は失敗する。

### 版と競合

- 版の一覧には、削除（`content` なし）と、今の版にならなかった内容（競合、`superseded`、`archive`）も入れる。
- 版の一覧は、新しい順に分けて返す。1 回の件数はサーバーが決める。続きがあれば `next` を入れ、デバイスは `before=` にその値を付けて続きを取る。`next` は件数の位置ではなく版を指す値にする（版が増えても、抜けと重なりが無いように）。
- `restore`: `currentVersion` が今の版でなければ `stale`。指定した版の内容を今の版にする。
- `resolve`: `currentVersion`（見ていた今の版。削除されていれば無し）が違えば `stale`。`conflict` は競合の内容を今の版にする。`both` は `path::conflict_name(名前, 競合を送ったデバイス, "MM-DD HH.MM", n)` の空いている名前に置く。
- `restore` と `resolve` も、大文字小文字（と Unicode の正規化）のみ違う名前を作らない。`restore` と `conflict` は、そのパスが今は無く、違う表記の名前がパスか親にあれば `name_taken`。`both` は、親の表記が違う場合は `name_taken`（競合は残す）。空いている名前を探す回数には上限を付ける。
- `author.deviceId` は、書いたデバイスの `x-pino-device`。`author.device` は表示する名前で、`deviceId` のデバイスの今の名前（pinohub のデバイスの一覧）。一覧に無いデバイスと、`deviceId` の無い記録は、記録した名前のまま（`commit` の `device`。`resolve`・`restore` は、`hello` で伝えた名前）。
- デバイスが同じかどうかは `deviceId` で決める（「このデバイス」の表示と、結果を受け取れなかった内容の引き取り）。`deviceId` の無い記録（`deviceId` を返さない前の版のサーバー）は、名前で比べる。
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

`Engine::sync_once`: フォルダと印の確認 → 中断の後始末 → 変更の取得 → 大文字小文字のみの改名の反映 → 残っている「元に戻す」の続き → ローカルの走査（削除がある場合は 2 回） → 3 者の比較 → 確認が必要な変化の判定 → 内容の送信と `commit` → ローカルの削除、移動、作成、取得 → パスごとに記録。送受信の前と回の後に、状態を `report_device` で伝える（失敗しても回は続ける）。どこで止まっても、次の回がディスクの状態から続ける。ローカルを変える操作の前には、毎回、印を確認する。

サーバーが `failed` と答えたパスは、理由を `problems`（`ProblemKind::Server`）に入れ、次の回で送り直す。

中断（`Interrupt`）を指示すると、次のファイルの区切りで回を終える（`Status::Interrupted`）。指示を取り下げるまで、次の回もすぐに終わる。中断では、1 つのファイルの送受信と、`commit` の 1 回の要求は、途中で切らない。送受信を途中で切るのは、`gate` が止めたときのみ。

同期フォルダの中の `.pino-sync/`:

| 場所 | 内容 |
| --- | --- |
| `folder.json` | 印（同期フォルダの ID）。追加時に 1 回だけ作る。無い・違う場合は何もしない |
| `tmp/` | 受信中のファイル |
| `aside/<ハッシュ>/` | 置き換えと削除の途中のファイル。中断した場合は次の回で戻す |
| `renaming/<深さ>/` | 大文字小文字のみの改名の途中（両方の名前を同じと扱うファイルシステム）。中断した場合は次の回で戻す |
| `trash/` | 同期で消したファイル（7 日間） |

状態の DB（SQLite）は、同期フォルダの外に置く。失っても、両方の内容を残してそろえ直す。

走査は、大きさ、更新日時、変更日時（Unix の ctime、NTFS の ChangeTime）、ファイル番号が前回と同じファイルのハッシュを使い回す。変更日時はプログラムが更新日時と一緒には戻さないので、大きさと更新日時を保った書き換えにも気付く（FAT・exFAT など変更日時が無い場所では気付かない）。Windows にはファイル番号が無いので作成日時を使う（置き換えたファイルは前のファイルと同じ作成日時になることがある）。エンジンは、ファイルを置き換える前と消す前に、そのパスの記録を捨てる。

### 内容を失わないための約束

- ローカルのファイルを消すのは、サーバーの削除の記録がある場合のみ。
- 前回そろえた記録が無いパスは、削除にしない。
- 走査できなかったパス、除外、リンク、使えない名前は、削除にしない。
- ファイルは直接消さず、上書きもしない。`aside` に移して内容を確認し、予定と違えば戻す。新しい内容は、何も無い場所にのみ置く。
- 編集と削除が重なった場合は、編集を残す。
- ファイルとフォルダが同じ名前になった場合は、ローカルの方を `名前 (デバイス 月-日 時.分)` に改名して、両方を残す。
- 置き換えたファイルの権限は、[ファイルの権限](#ファイルの権限) の通りにする。
- 同期フォルダの中の、別のファイルシステムをマウントした場所は同期せず、`problems` に入れる（外れた時に、空のフォルダを削除と扱わないため）。
- アプリ（`EngineConfig::gate`）が止めている間は、何も読まず、送らず、変えない。走査の後、ローカルを変える操作の前、ファイルを送る前にも確認する。送受信の間も 256 KiB ごとに確認して、止まっていれば、そのファイルを途中で切る（次の回で、そのファイルを最初から送り直す）。Android は「すべてのファイルへのアクセス」が無い間（見えないファイルを削除と扱わないため）、モバイル通信で同期しない間、SD カードが取り付けられていない間と取り出している間（`Hold::Absent`。状態は `FolderMissing`）。

### サーバーが戻った場合、初回の場合

- `reset` を受けたら、前回そろえた記録を捨てて両方を合わせ直し、**ローカルのファイルを置き換える変化は、1 件でも確認を出す**（`MassChange::rolled_back`）。合わせ直しが終わるまで続ける。
- 追加の時に内容が違うファイルは、最初の回の前に `set_join_choice` で選ぶ。`Download` は `archive` を送って今の版を受け取り、`Upload` は今の版を元にした `put` を送る。置き換わる内容は版に残る。
- 選択が無い場合（状態の DB を失った後など）は、「最新を採用」では `archive`、「手動で選択」では競合にする。

### 「元に戻す」

対象を状態の DB に書いてから始める。終わっていないパスは、送りも受けもしない。接続が切れる・アプリが終了する場合は、次の回が続きを実行する（終わっていない間は `undo_waits` が真）。

- 自分の変化を戻す: 今の内容を `archive` で版に残し、前回そろえた内容を受け取る。**確認で表示した内容と今の内容が違うファイルは、戻さずに新しい変更として扱う。** 削除を戻す前に同じパスにファイルを作った場合も同じ。変更の後に削除した場合は、内容を残す側に倒してサーバーのファイルを受け取る。
- 届いた変化を戻す: このデバイスの内容を `put` で今の版にする。確認を出した後に他のデバイスが変えたパスは、上書きしない（「手動で選択」は競合、「最新を採用」は版に保管）。

### アプリから使う

| 操作 | 関数 |
| --- | --- |
| 追加の確認 | `check_new_root`（入れ子など）、`preview`（件数、内容が違うパス、片方のみの件数と大きさ、同期できないファイル） |
| 追加・再開 | `Engine::add`・`Engine::open`（`Remote` は `HttpRemote::new`） |
| 一時停止・解除 | `set_paused`・`remove` |
| 実行中の回の中断 | `interrupt_handle`。`Runner` は `interrupt_then`（中断してから実行）・`stop` |
| 追加の時の選択 | `set_join_choice` |
| 確認待ち | `pending_confirmation`・`pending_paths`（対象のパスと、削除かどうか。共有の側は件数のみ）・`approve`（反映）・`revert`（元に戻す）・`undo_waits`（「元に戻す」が終わっていない） |
| 履歴 | `Remote::history`・`change`・`revert_change` |
| 競合 | `conflicts`・`resolve_conflict` |
| 版 | `Remote::versions`（すべて）・`versions_page`（1 ページ）・`restore` |

`SyncReport::status`: `UpToDate`（最新）、`Syncing`（残りがある）、`Interrupted`（中断した）、`Paused`、`NeedsConfirm`（確認が必要）、`Offline`、`FolderMissing`・`RemoteFolderMissing`（フォルダが見つかりません）、`DiskFull`（空き容量不足）、`UpgradeRequired`（アプリかサーバーの更新が必要）、`Failed`。競合は `conflicts`（その回の開始時の件数）と `new_conflicts`、同期できないファイルは `problems`。

いつ同期するかは、エンジンの外で決める。`Runner` は別スレッドでエンジンを動かし、`Triggers`（定期の間隔、ファイルの監視）はいつでも変えられる。`sync_now` で 1 回実行し、`set_paused` は `run` から呼ぶ。監視を作れなかった場合は `watch_failed` で分かる。`Triggers::default()` は、指示があるまで何もしない。監視は、除外の初期値に当たる変化を無視し（回では一覧のとおりに扱う。初期値の行を外して、直前の回で対象にした変化は無視しない）、作れなかった場合は次の回の前に作り直す。`sync_now` の回でも作り直す（取り外して付け直したドライブでは、監視が何も知らせずに止まるため）。監視がある場合、残りのある回の後は間隔を延ばしながら（最長 5 分）再試行する。接続できない回などは、次のきっかけまで待つので、アプリは定期の間隔も指定する。

`HttpRemote` は同期の（blocking の）クライアントを使う。非同期のランタイムの中では作らない・呼ばない。

### PC の Pinohub

`app/src-tauri/src/sync/`（Windows・Linux。画面は `app/src/components/sync/`、ベータ）。同期フォルダが無い間は何も動かしません。

| ファイル | 役割 |
| --- | --- |
| `host.rs` | フォルダごとの `Runner`。追加、解除、一時停止、確認待ち、競合、履歴、前後の内容、戻す操作、サーバーの同期フォルダと共有の中身 |
| `remote.rs` | 要求ごとに、今のサーバーのアドレスと経路で `HttpRemote` を作ります |
| `store.rs` | `local/sync/` の読み書き（[data.md](data.md)）。このデバイスのみの対象外 |
| `tree.rs` | 対象外を選ぶ、ファイルの一覧。条件ごとの行の追加と削除 |
| `view.rs`・`news.rs` | 画面に出す状態と、通知すること |
| `mod.rs` | コマンド、トレイ、通知、push、接続、更新と終了 |
| `cli.rs` | `3pino-works sync` の要求 |
| `english.rs` | 画面のエラーの文を、CLI の英語にする対応表 |

- **きっかけ**: 起動時、ファイルの監視（3 秒変化が無い後）、10 分ごと、サーバーの push、接続し直した時とアドレスの変更、スリープからの復帰、「今すぐ同期」。
- **中断**: 一時停止と解除は、実行中の回をファイルの区切りで終えます。終わるまでは「停止処理中」です。
- **終了と更新**: 実行中の回をファイルの区切りで終え、最長 5 秒待ちます。途中で終了しても、次の回が続けます。更新で終了しなかった場合は、90 秒後に再開します。
- **「元に戻す」**: 終わらなかった場合は、完了まで「元に戻す処理中」を出します。
- **最終同期**: 残りの無かった回のみで更新します。
- **サーバーが未対応**: 同期の API が空の 404 の場合は「サーバーが未対応です」を出します。
- **サーバーの切り替え**: フォルダは追加したサーバーを記録します。別のサーバーに共有のフォルダが無い場合は「サーバーが変更されました」を出し、何も変えません。
- **気付くための表示**: ナビの数字（競合、確認待ち、停止したフォルダ）、トレイの点、通知（1 回）。
- **履歴の前後**: 文章（256 KB までの UTF-8）は行の差分、画像（10 MB まで）は前と後、他は大きさを出します。
- **追加とダウンロード**: ダウンロードの置き場所の初期値は、ドキュメントの中の同じ名前です。無いフォルダは、ダウンロードの場合のみ作ります。内容が違うファイルは、開始の前に選びます（`JoinChoice`）。
- **対象外の画面**: このデバイスと共有のファイルを合わせた一覧（`tree.rs`）か、指定の文字列で編集します。一覧は「条件」（初期値は「すべて」）を選び、その条件の行を足すか外します。同じ条件の他の行にも当たるパスは `!` の行で戻します。他の条件で対象外の行には、条件の札を出します。「このデバイス」で選んだ行は、このデバイスのみの指定（指定の文字列では `this:`）に書きます。指定は、保存の前に書き間違いを行の番号と一緒に出します。条件のデバイス名が tailnet に無い場合は、この画面とフォルダの画面に出します。一覧に条件が無く、条件に未対応のアプリのデバイスがある場合は、その名前を出します。追加とダウンロードの前に選んだ内容は、開始の時に書き込みます。
- **全デバイスで解除**: サーバーの登録を外します。他のデバイスは、次の回に `FolderList.removed` で確認して自分の登録を外し、通知します。ファイルは残します。サーバーが知らないだけのフォルダ（別のサーバー、DB の復元）は、登録を外しません。
- **追加できない場所**: ドライブ全体、ホームとその外側、Pinohub と 3pino Works のフォルダ（以前の設定フォルダを含む）とその外側、同期中のフォルダの内側と外側。画面からは、選択画面が返したフォルダと、ダウンロードの初期値のみを受け付けます。
- **他の同期ツール**: Syncthing・Dropbox・Nextcloud・Resilio Sync の印のファイルと OneDrive のフォルダを見つけた場合は、追加の画面で警告します。
- **CLI**: `3pino-works sync`（[sync-cli.md](../docs/sync-cli.md)）は、起動中の Pinohub に依頼する。アプリは `cli.rs` で、画面のコマンドと同じ `SyncHost` の関数を呼ぶ。要求の型と通信は `crates/sync-ipc`。tauri-kit の `dev_ipc::local`（チャンネル `sync`、同じ利用者のみ、Windows は管理者として実行中も接続できる）を使う。画面の「選択したフォルダのみ受け付ける」制限は適用しない（追加できない場所は同じ）。CLI の表示は英語で、ホストのエラーは `english.rs` で置き換える（ホストに文を足したら、対応表にも足す。足らないと試験が失敗する）。
- **診断ログ**: 状態と件数のみで、ファイル名とパスは入れません。

試験は `src/sync/tests.rs`。`testing` のメモリー上のサーバーと一時フォルダで、追加から解除、2 台の競合、確認待ち、再起動、サーバーの切り替えを試験します。

### Android の Pinohub

Android 11 以降（「すべてのファイルへのアクセス」が必要）。画面は PC と同じ。同期の処理は PC と同じ Rust で、同期専用のプロセス（`dev.pinohub.app:sync`）が JNI で読み込んで実行する（Tauri の Rust は画面のプロセスにあり、画面を閉じると終わるため）。同期フォルダが無い間は読み込まない。

**プロセスを分ける理由**: Android（vold）は、SD カードを取り出すときに、カードのファイルを開いているプロセスを終了させる。常駐のプロセス（`dev.pinohub.app`）には VPN、サーバーとの接続、通知があるので、同期は別のプロセスで動かす。

- 常駐のプロセスは、同期フォルダがある間と追加している間、`:sync` の `SyncService` に bind する（サービスが動いていれば、`:sync` は凍結もメモリ不足による終了もされにくくなる。終了しても、システムが起動し直す）。きっかけは `SyncProvider` で伝える。
- 画面は `CoreProvider` の `sync` で頼み、常駐のプロセスが `:sync` に渡す。
- `:sync` は、接続の経路と設定を、常駐のプロセスに尋ねる（`sync_env`。SharedPreferences は、プロセスをまたいで読み書きしない）。
- 2 つのプロセスの間は、unstable な参照で呼ぶ（`Core.ask`）。stable な参照では、呼んだ側も、相手と一緒に終了させられる。
- 索引の DB と一覧を書くのは `:sync` のみ。常駐のプロセスは、一覧（`folders.json`）を読むのみ。

| ファイル | 役割 |
| --- | --- |
| `app/src-tauri/src/sync/android.rs` | JNI の入口（`host.rs`・`view.rs` は PC と同じ） |
| `plugins/hub` の `sync/SyncEngine.kt` | `:sync`: 読み込み、きっかけ、進めてよいかの答え（`gate`）、ストレージの状態 |
| `sync/SyncCore.kt` | 常駐のプロセス: きっかけと画面の依頼を `:sync` に渡し、bind する |
| `sync/SyncProvider.kt`・`sync/SyncService.kt` | `:sync` への入口と、bind を受けるサービス |
| `sync/SyncBridge.kt` | Rust が Android に頼むこと（接続の経路、ストレージの状態、通知、ログ） |
| `sync/SyncNetwork.kt` | 物理ネットワークが従量制か（VPN は従量制かが分からないため除く） |
| `sync/SyncJob.kt` | 定期のジョブ |
| `sync/FolderPath.kt` | 選択画面とファイル管理アプリのフォルダと、パスの変換 |

- **きっかけ**: サーバーの push、サーバーへの接続、ネットワークの変化、SD カードの取り付けと取り出し、15 分ごとのジョブ（`JobScheduler`。省電力中は後になる）、プロセスの開始（再起動と更新の後を含む）、ファイルの監視（プロセスが動いている間）。PC の定期の回（10 分）は使わない。常駐サービスが停止中は、Android がプロセスを凍結するので、ジョブの間隔のみで同期する。
- **眠らせない時間**: 起こされた同期が終わるまで、`PARTIAL_WAKE_LOCK` を持つ（ジョブの上限と同じ最長 10 分）。
- **モバイル通信**: 「モバイル通信でも同期」（Settings。初期値オフ）がオフの間は、従量制のネットワークで同期しない（「Wi-Fi 接続待ち」）。送受信の途中で従量制に切り替わった場合も、そこで切る。Wi-Fi に戻ると続きを行う。
- **SD カード**: 取り付けられていない間と取り出している間（`MEDIA_EJECT` を含む）は、カードの何も開かない（「フォルダが見つかりません」）。通信を待つ間にカードのファイルを開いたままにしないように、カードのフォルダの送受信は、1 MiB ずつ開いて閉じる（`EngineConfig::removable`）。大きいファイルの読み取りも、取り出しが始まると途中で切る。
- **権限が無い間**: 何も読まず、送らず、変えない（「権限が必要」）。印と通知は権限の仕組み（[permissions.md](permissions.md)）が出す。
- **置き場所**: 共有ストレージと SD カードの中。ストレージ全体、`Android/data`・`Android/obb`、アプリのフォルダ、`.3pino-works` は追加できない。ダウンロードの初期値は `Documents/<名前>`。
- **対象外の初期値**: PC と同じものに、`.pending-*`・`.trashed-*`（MediaStore の作りかけとゴミ箱）を加える。他のアプリが既にあるファイルを「書き込み中」（`IS_PENDING`）にすると、MediaStore は `.pending-<数字>-NAME` に改名するので、これがある間は、NAME を状態不明として、削除も受信もしない（`EngineConfig::media_store`）。
- **ファイルはそのまま**: カメラの HEVC・HDR の動画を変換して渡されないよう、対応する形式を宣言する（`res/xml/pinohub_media_capabilities.xml`）。写真の位置情報は「すべてのファイルへのアクセス」があれば削られない。
- **空き容量**: PC と同じく、受け取るファイルのほかに 1 GiB の空きが無い場合は、受け取らない。SD カード（内部ストレージの外）は、Android の動作に使わないので、残さない。
- **通知**: PC と同じ（競合、確認待ち、停止）。チャンネル「Sync」。常駐の通知は増やさない。
- **画面の更新**: イベントが無いため、画面を表示していて同期フォルダがある間は、状態を読み直す。

### 制限

- `commit` は 1 回の同期で 1 件（`MAX_COMMIT_BYTES`、32 MiB）。1 回の変化が約 10 万件を超えるフォルダには、分割が必要。
- 転送は、途中から再開できない。

## アプリの設定

各アプリの設定を、利用者のデバイスの間でそろえる（Windows・Linux・Android 11 以降）。PC は `~/.3pino-works/`、Android は各アプリが共有ストレージに置くコピー（`/storage/emulated/0/.3pino-works/`。tauri-kit の `shared-settings`）が対象。Sync の一覧に固定の項目として常にあり、デバイスごとに 1 回「開始」する。

| 場所 | 中身 |
| --- | --- |
| `sync-protocol` の `app_settings` | そろえるファイル（デバイスとサーバーで同じ） |
| `sync-core` の `app_settings` | そろえるアプリと、中身のある設定ファイルの判定 |

- **サーバー**: 利用者ごとの API `/pinohub/api/sync/private`（内容は `/pinohub/api/sync` と同じ；`HttpRemote::app_settings`）の、同期フォルダ `apps` 1 つ。原本は共有の外にある。この同期フォルダは解除できない。
- **そろえるファイル**: `fixplor/settings.jsonc`、`offsave/settings.jsonc`、`disnans/settings.jsonc`、`widfull/settings.jsonc`、`disnans/drafts/<SHA-256>.json`、Kakiume の `settings.jsonc`・`user/`・`app/dictionaries/`（書きかけの一時ファイルと `.` で始まる名前を除く）、テーマの `shared/settings.jsonc` と `shared/themes/*.css`。学習履歴は別の方法でそろえる（下の「Kakiume」）。他はすべて対象外で、デバイスとサーバーの両方が拒否する（パスワードと鍵の `secrets/`、デバイスごとの `local/`、`cache/`、`logs/` など）。対象外の一覧は画面に出さず、変えられない。監視も対象外の変化を無視する。
- **Android でそろえるもの**: 共有ストレージにコピーを置く Fixplor と Widfull、テーマの `shared`（Pinohub がアプリに渡す。[link.md](link.md#テーマandroid)）のみ（`PHONE_APPS`）。Disnans と Offsave は置かないため送受信せず、Kakiume は Android では対象外。
- **サーバーが受け付けるアプリ**: 同期フォルダの `apps`（テーマは `shared`）。空なら `FIRST_APPS`（Fixplor・Offsave・Disnans）だけを同期する（前の版のサーバーは他を拒否するため）。
- **前の版のアプリ**: PC は、`<アプリ>/app/local/migration-state.json`（移っていないアプリは `<アプリ>/local/migration-state.json`）に記録が無いアプリの分をそろえない（Fixplor は `index-ignore`、Disnans は `settings`）。前の版は、更新のときの移行で、届いた設定を古い設定で置き換えるため。Kakiume は `app/local/` の `sync`（届いた設定と学習を IME の再起動なしで反映する版が、ファイルを `user/` と `app/` に移した後に書く）。以前の配置のファイルが残る Kakiume には、「サインインし直して Kakiume を開くと同期開始」を出す。Android は記録が各アプリの内部領域にあるため、入っている版で判定する（`sync/SyncApps.kt`。Fixplor 0.1.80-beta.5、Widfull 0.0.4-beta.1 以降）。前の版は、このデバイスだけの値をコピーに書くため。入っていないアプリの分はそろえる。どちらも、更新が必要な場合は「<アプリ> の更新が必要」を出す。
- **中身の無い設定**: JSONC のオブジェクトとして読めない設定ファイルは、送らず、置き換えない（`ProblemKind::Unreadable`）。空か、`version`・`schemaVersion`・null の値のみのファイルは送らず、サーバーの内容にする。
- **参加後に現れたファイル**: 設定ファイル、テーマ、Kakiume のファイルは、記録の無いものがサーバーと違う場合、サーバーの内容にする（置き換わる内容は版に残る）。登録語は除き、両方の語を合わせる。
- **開始**: サーバーに設定が無ければ、このデバイスの設定を送る。ある場合は、内容が違うファイルについて、サーバーの内容（初期値）かこのデバイスの内容かを選ぶ（`JoinChoice`）。置き換わる内容は版に残る。
- **競合**: 初期値は「最新を採用」。「両方を残す」は無い（別の名前のファイルは読まれない）。
- **削除**: 設定ファイルとフォルダの削除は送らず、サーバーのものを受け取り直す（1 台でアプリを初期化しても、全デバイスの設定は置き換わらない）。下書き（`disnans/drafts/`）の削除は送る。
- **デバイスの記録**: `local/sync/app-settings.json`（前の版の Pinohub は読まない）。Android の常駐のプロセスは、この記録も同期フォルダとして数える（`SyncCore.hasFolders`）。同期していた相手（サーバーのフォルダ、印）が無くなった場合やサーバーを変えた場合は、「開始」し直す。
- **他の同期ツール**: `.3pino-works` を同期している場合は、「開始」の画面で警告する。`.3pino-works` を手で選んで追加することはできない。

### Kakiume

PC のみ。Kakiume をそろえるデバイスは、最初に `kakiume/app/local/pinohub-sync.json` を書く。dotfiles の同期（`dotfiles-sync`）は、これがあるデバイスの Kakiume を扱わない。同期を停止しても残す。

印が無いのに Kakiume の同期の記録がある場合は、フォルダが作り直されている。`kakiume/` の記録を破棄し、参加するデバイスと同じに比べる。無いファイルは削除として送らず、サーバーの内容を受け取る。

- **学習履歴**（`app/learning.tsv`・`app/mode_learning.tsv`、`app_settings::JOURNALS`）: 同期のファイルではなく、行を足し合わせる。版・競合・変更履歴・画面への表示は無い。内容は入力した文章なので、ログと問題の表示に出さない。
  - デバイスは `POST /folders/{id}/journal`（増えた行）か `GET`（増えていない場合）で送り、返った行のうち足りないものをファイルの末尾に追記する。ファイルは書き換えない（IME が同時に追記し、増えた分だけを読む）。
  - どこまで取り込んだかは、位置とその行のハッシュで持つ。ファイルを削除した場合は全体を受け取り直し、サーバーが前の状態に戻った場合は全行を送り直す。
  - 追記では同期もプッシュ通知も始めない。10 分ごと・起動・接続・他の変更の同期で運ぶ。
- **登録語**（`user/user_dictionary.tsv`）: 両方で変えた場合は、サーバーが元の版との 3 方向で行を合わせる（`lines::three_way`、応答は `OpResult::Merged`）。どちらかで削除した行は戻らない。元の版が無い場合（参加するデバイス）は、両方の行を残す。1 行目が `# kakiume-user-dictionary 1` でないファイルは、デバイスは送らず（空ならサーバーの内容にする）、サーバーは拒否する。
- **辞書**（`app/dictionaries/`）: 他のファイルの後、同期 1 回に 1 つずつ送受信し、残りは続けて次の回で運ぶ（最初は約 540 MB あり、続けて送ると他のアプリの設定がその間待つ）。

試験は `crates/sync-core/tests/app_settings.rs`、`app/src-tauri/src/sync/tests.rs`、`plugins/hub` の `sync/SyncTest.kt`。

## 試験

`crates/sync-core/tests` が、`testing` の試験を、メモリー上のサーバー（HTTP 経由）に向けて実行する。CI は `sync`（Linux・Windows）。乱数の操作は 5 つの種で実行し、失敗すると種を表示する（`PINOHUB_SYNC_SEED` でその種だけを再現。時刻で決まる部分は同じにならない場合がある）。

| 失う場合 | 試験（`testing::scenarios`） |
| --- | --- |
| 大量の削除・書き換え | `large_changes_are_applied_and_can_be_undone`、`sends_of_one_entry_are_taken_back_together`、`share_rewrites_are_applied_and_can_be_undone` |
| 全体が空になる削除 | `emptied_folder_can_be_applied`、`incoming_deletions_can_be_refused`、`confirmation_covers_only_what_was_shown`、`an_emptied_share_waits_and_keeps_what_is_added` |
| 履歴と戻す操作 | `changes_close_in_time_are_one_entry`、`an_entry_is_taken_back`、`a_folder_is_put_back_to_a_point` |
| デバイスの状態、共有の一覧 | `devices_report_how_they_stand`、`share_entries_are_listed` |
| 対象外 | `an_edited_exclude_list_is_used`、`excluding_does_not_delete`、`excluding_on_a_device_does_not_delete` |
| 条件の追加と削除、デバイス名の変更、対象に戻した古い内容 | `conditions_delete_nothing`、`an_old_copy_left_out_does_not_win` |
| `deviceId` の無いサーバー | `tests/device_ids.rs` |
| 「元に戻す」の中断、後の編集 | `interrupted_undo_is_finished`、`undo_keeps_later_edits`、`undo_leaves_later_edits` |
| 実行中の回の中断 | `cycles_end_between_files` |
| サーバーの内部のエラー | `server_failures_have_a_reason` |
| 版の一覧の分割 | `versions_come_in_pages`、`tests/http.rs` |
| 登録前の件数、追加の確認 | `share_is_counted_without_registering`、`preview_tells_the_differences`、`join_choice_decides_what_differs` |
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
| 権限 | `permissions_are_kept`、`permission_alone_makes_no_conflict`、`a_storage_without_permissions_sends_none`、`the_execute_permission_is_not_lost`、`permissions_are_synchronised`、`permissions_of_two_devices_are_merged`、`permissions_converge` |
| 権限: 更新の直後、保てないドライブ、前の版との混在 | `nothing_changes_right_after_an_update`、`a_storage_without_permissions_sends_nothing_again`、`versions_without_permissions_lose_no_content`、`a_server_without_permissions_is_not_sent_to_again` |
| 容量不足 | `no_space` |
| 書き込み中 | `file_being_written` |
| 共有の上書き | `share_overwrite_keeps_the_previous` |
| 時計のずれ | `clocks_do_not_matter` |
| リンク | `links_are_not_followed` |
| 不正なパス | `bad_paths_are_refused` |
| 全体 | `random_operations`（種ごとに 1,000 回） |
| 権限が無い間（Android） | `a_held_folder_sends_and_deletes_nothing` |
| 送受信の途中の停止、SD カードの取り出し（Android） | `a_hold_ends_a_transfer` |
| 他のアプリが書き込み中にする（Android） | `a_file_being_written_is_not_deleted` |
| 大きさと日時を保った書き換え | `a_rewrite_with_the_same_time_is_sent` |

Android 側は、`app/src-tauri/src/sync/tests.rs`（`a_held_folder_says_so_and_goes_on_later`）と、`plugins/hub` の `sync/SyncTest.kt`・`core/CoreMethodsTest.kt`。エミュレーターでは、リリースに無い x86_64 のコア（`core/build.sh` の `android/amd64`）が要る（arm64 のコアは、変換では動かない）。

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
- `share_delete_unnoticed` は、共有から消すだけで、索引に入れない。
- `share_notice` は、共有を読んで索引に入れてから戻る（照合を 1 回実行する）。同期フォルダが空になる変化は、確認待ちにする。
- `age_history` は、履歴の時刻を指定した時間だけ前にする。
- `snapshot`・`restore` は DB のみを写して戻す。`set_storage` は保存先の印を外す・戻す。
