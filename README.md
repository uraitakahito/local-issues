# local-issues

ほかの開発者に共有しない、HUMAN と AI だけの課題の置き場のサーバー。課題を SQLite に持ち、Jira・GitHub の課題と n 対 n で結ぶ。API は Smithy で定め、roster が呼ぶ。Jira・GitHub の共有の課題には対のローカルの課題を持ち、ローカルの課題の下に子の課題を下げられる。課題の中身はこの repo には入らない（手元の container の volume にだけ置く）。バージョンを出して動かしている（変えたことは [CHANGELOG.md](CHANGELOG.md)、動かし方は [本](https://uraitakahito.github.io/local-issues/)）。

A local-only issue store for one person and their AI agents, not shared with other developers. It keeps issues in SQLite and links them many-to-many with Jira and GitHub issues. The API is defined in Smithy and called by roster. A shared Jira or GitHub issue can have one local counterpart issue, and local issues can have child issues. The issues themselves never enter this repository (they live only in a local container volume). It is released and in use (see [CHANGELOG.md](CHANGELOG.md) for changes and [the book](https://uraitakahito.github.io/local-issues/) for how to run it).
