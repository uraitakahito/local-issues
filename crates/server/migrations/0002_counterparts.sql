-- 0.3.0 の移行（t-ga44）: 対の課題と子の課題。出した移行（0001_init.sql）は替えない（sqlx が当てた移行の checksum を DB に残すため。
-- ci/check-migrations.sh が見る）。この移行を当てた DB は、前のバージョン（0.2.1 まで）では開けない（sqlx が知らない移行を見て落ちる）。
--
-- - issues に 3 つの欄を足す（今の行はみな null。表は 0001 から strict なので、足した欄も型を守る）:
--   - counterpart: 対の外の課題の Key（Jira の ABC-12 か GitHub の owner/repo#12。GitHub は小文字に寄せる）。外の課題 1 つに対は 1 つ
--     （一意の索引 issues_counterpart）。題と状態は roster の読み直し（SyncCounterpart）が書く。
--   - parent: 親のローカルの課題の番号（1 つ。自分は親にできない。輪は server が断る）。子を引く索引 issues_parent。
--   - counterpart_lost_at: roster が対の外の課題を読めないと書いた時刻（読めない間の初めの時刻）。対の課題にだけ在る。
-- - 0001 の注「設定（会社の GitHub の owner の一覧など）」は 0.1.0 の時の字。settings の表は 0.2.0 から、出してよい GitHub の owner の
--   一覧（行の名 allowed_owners）を持つ（0.1.0 の company_owners の行は読まずに残す）。出した移行は替えないので、ここに書く。

alter table issues add column counterpart text
    -- GitHub の Key（# を持つ）は小文字に寄せて持つ（external_refs と同じ決まり）。
    check (counterpart is null or instr(counterpart, '#') = 0 or counterpart = lower(counterpart));

alter table issues add column parent integer references issues (number)
    check (parent is null or parent <> number);

alter table issues add column counterpart_lost_at text
    check (counterpart_lost_at is null or counterpart is not null);

-- 外の課題 1 つに対は 1 つ（対の Key から課題を引くのにも使う）。
create unique index issues_counterpart on issues (counterpart) where counterpart is not null;

-- 親から子を引く。
create index issues_parent on issues (parent) where parent is not null;
