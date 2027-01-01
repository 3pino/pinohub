# マウスとキーボードの共有

PC のマウスとキーボードで、画面の端から、同じ利用者の他のデバイスを操作する。

## 端の取り込み（PC）

`app/src-tauri/src/share/capture`。取り込みの部品は [lan-mouse](https://github.com/feschber/lan-mouse) の `input-capture`（Linux は layer-shell、Windows は低レベルフック）。公開された 0.5.0 には、取り込みが終わらない不具合の修正が無いので、git の版を固定して使う。

- **別のプロセス**: Pinohub のバイナリを `--share-capture` で起動する。固まった取り込みは、プロセスが終わるまで入力を持ち続けるため。子は、主のループが 3 秒止まると自分で終わる。親は、3 秒何も言わない子を終わらせる。
- **戻るキー**: Meta+Shift+Esc は子の中で処理する。相手や親が固まっていても戻れる。利用者は変えられない。
- **ボタンを押したまま端に来た場合**（Windows）: すぐ返す。相手はボタンを押したことを受け取っていないため。Linux は、ドラッグの間はコンポジターが端にポインターを渡さない。
- **配列**: 越えるたびに調べる。Linux は KDE の D-Bus `org.kde.keyboard`（動いているプログラムには、取り込みからは切り替えが伝わらない）。Windows は、P の右のキーが `@` なら JIS。
- **Windows の半角/全角・カタカナひらがな・英数**（JIS）: 離したイベントが来ないので、押したときに、押すと離すを送る。
- **入る高さ**: Windows はポインターの位置を送る。Wayland は、ポインターがどこから出たかを教えないので、送らない。

### 子とのやり取り（1 行ずつ）

| 向き | 行 |
| --- | --- |
| 親 → 子（stdin） | `sides <端,...>`（見る端。空なら無し）、`release`。stdin が閉じると終わる |
| 子 → 親（stdout） | `ready`、`alive`（1 秒に 2 回）、`error <理由>`、`enter <端> [<端に沿った位置 0〜1>]`、`leave` |
| 〃（`enter` と `leave` の間。相手にそのまま渡す） | `layout jis\|us`、`key <Linux のキー番号> <0\|1>`、`btn <番号> <0\|1>`、`move <dx> <dy>`、`wheel <軸> <1/120 ノッチ>` |

## 試験

- `app/src-tauri/tests/share_capture.rs`: 画面の無い KWin の中で、子を起動し、`org_kde_kwin_fake_input` で端を越えて、出る行を確かめる。`scripts/share-capture/run.sh` で動かす（CI でも動く）。起動中のデスクトップには使わない。
