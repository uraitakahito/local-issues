-- local-issues の表（AI-119 の plan-6 の「データの形」）。課題の中身はこの DB にだけ置く（repo にも記録にも写さない）。
-- 時刻は local-issues の字（UTC・ミリ秒まで・24 字。src/db.rs の stamp）。誰かは roster が送る名（CEO・メンバーのセッションの名）。

-- ローカルの課題。番号は 1 から（AUTOINCREMENT: 消した番号も使い直さないので、番号は重ならない）。外へは local-<番号> の形で出す。
-- 状態: todo（未着手）・in_progress（進行中）・waiting（待ち）・done（済み）。
-- 上げた印（raised_*）は、CEO が先に始める物として上げた時だけ在る。時刻・誰・CEO の言葉はそろって在るか、そろって無い。訳は任意。
create table issues (
    number integer primary key autoincrement,
    title text not null check (length(title) between 1 and 200),
    body text not null default '',
    status text not null check (status in ('todo', 'in_progress', 'waiting', 'done')),
    created_at text not null,
    created_by text not null,
    updated_at text not null,
    updated_by text not null,
    raised_at text,
    raised_by text,
    raised_words text,
    raised_reason text,
    -- 待ちの長さと種類（先回りして片付けられる課題の、待つ物）。種類と分はそろって在るか、そろって無い。
    wait_kind text check (wait_kind in ('build', 'deploy')),
    wait_minutes integer check (wait_minutes between 1 and 1440),
    check ((wait_kind is null) = (wait_minutes is null)),
    check ((raised_at is null) = (raised_by is null) and (raised_at is null) = (raised_words is null)),
    check (raised_at is not null or raised_reason is null)
) strict;

-- 一覧の頭（上げた印の新しい順）を引く。
create index issues_raised on issues (raised_at desc) where raised_at is not null;

-- 外の課題の写し。写すのは Key・URL・題・状態・写した時刻だけ（本文・コメントは写さない）。
-- Key は Jira の ABC-12 か、GitHub の owner/repo#12（owner と repo は小文字に寄せる）。roster が読んで送る（local-issues は外へつながらない）。
create table external_refs (
    key text primary key,
    tool text not null check (tool in ('jira', 'github')),
    url text not null,
    title text not null,
    state text not null,
    copied_at text not null,
    -- GitHub の Key は小文字に寄せて持つ（Org/Repo#1 と org/repo#1 を 1 行にする）。
    check (tool <> 'github' or key = lower(key))
) strict;

-- 結び（n 対 n）。相手は local-<番号>・roster の t-xxxx・外の課題の Key。
-- 種類: related（関わる）・part_of（分けた一部）・blocked_by（待たされる）。
create table links (
    issue integer not null references issues (number),
    target text not null,
    kind text not null check (kind in ('related', 'part_of', 'blocked_by')),
    created_at text not null,
    created_by text not null,
    primary key (issue, target, kind)
) strict;

-- 相手から結びを引く（外の課題 1 つに結ぶローカルの課題）。
create index links_target on links (target);

-- 設定（会社の GitHub の owner の一覧など）。値は JSON の字。
create table settings (
    name text primary key,
    value text not null,
    updated_at text not null,
    updated_by text not null
) strict;
