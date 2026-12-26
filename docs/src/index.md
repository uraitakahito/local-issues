# local-issues

CEO と AI だけが使う、手元の課題の置き場のサーバー。会社の GitHub に書けない細かい課題を、手元で書いて回すための物。

| 持つ物 | 中身 |
|---|---|
| ローカルの課題 | 番号（`local-12`）・題・本文・状態・CEO が上げた印 |
| 外の課題の写し | Jira（`ABC-12`）と GitHub（`owner/repo#12`）の課題の Key・URL・題・状態だけ |
| 結び | ローカルの課題と、外の課題・roster の課題・別のローカルの課題を n 対 n で結ぶ |

- 課題の中身は、手元の container の volume にだけ置く。この repo には入らない。試験と例は作り物の Key（`EXAMPLE-1`・`example/repo#1`）だけを使う。
- 外（Jira・GitHub）へはつながらない。外の課題は roster が読んで、写しを渡す。
- API は Smithy で定め、roster（`roster task …`）が呼ぶ。画面は別の repo（local-issues-view）が API を読んで描く。

作っている途中（まだ版を出していない）。作る段は [開発](development.md)。
