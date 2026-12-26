# local-issues

CEO と AI だけが使う、手元の課題の置き場のサーバー。課題を SQLite に持ち、Jira・GitHub の課題と n 対 n で結ぶ。API は Smithy で定め、roster が呼ぶ。課題の中身はこの repo には入らない（手元の container の volume にだけ置く）。作りかけです。

A local-only issue store for one person and their AI agents. It keeps issues in SQLite and links them many-to-many with Jira and GitHub issues. The API is defined in Smithy and called by roster. The issues themselves never enter this repository (they live only in a local container volume). Work in progress.
