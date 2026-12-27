//! 課題の操作: 足す・読む・一覧・変える・結ぶ・外す・上げる・下げる・対にする。
//!
//! - 番号は DB が採る（AUTOINCREMENT。書く接続は 1 本なので、同時に足しても重ならない）。
//! - 一覧の並び: 上げた印のある課題を上げた時刻の新しい順（同じ時刻は番号の大きい順）に頭へ、残りを番号の小さい順。
//!   次のページの印は、前のページの終わりの課題の並びの鍵（`r:<上げた時刻>:<番号>` か `n:<番号>`）。
//! - 結びの相手の Key は core の [`LinkTarget`] で読んで整えた形で持つ（GitHub は小文字に寄せる）。外の課題の写しは、
//!   同じ形の Key で引く（[`crate::refs`] も同じ形で入れる）。
//! - 対の課題（`counterpart` を持つ）: 外の課題 1 つに 1 つ（一意の索引）。題と状態は roster の読み直し（[`crate::refs`] の
//!   `SyncCounterpart`）と `PairIssue` だけが書き、`UpdateIssue` では替えない（読めない対を訳つきで済みにするのを除く）。
//! - 子の課題（`parent` を持つ）: 親はローカルの課題 1 つ。無い課題・自分・自分を祖先に持つ課題は親にできない。
//!   ローカルの課題どうしの `part_of` の結びは断る（親を使う）。親が済んでも子は閉じない。
use std::collections::HashMap;
use std::sync::Arc;

use aws_smithy_types::DateTime;
use aws_smithy_types::date_time::Format;
use local_issues_core::key::{ExternalKey, LinkTarget, LocalNumber};
use local_issues_sdk::error::{
    CreateIssueError, GetIssueError, LinkIssueError, ListIssuesError, LowerIssueError,
    PairIssueError, RaiseIssueError, UnlinkIssueError, UpdateIssueError,
};
use local_issues_sdk::input::{
    CreateIssueInput, GetIssueInput, LinkIssueInput, ListIssuesInput, LowerIssueInput,
    PairIssueInput, RaiseIssueInput, UnlinkIssueInput, UpdateIssueInput,
};
use local_issues_sdk::model::{ExpectedWait, ExternalRef, Issue, IssueSummary, Link, Raise};
use local_issues_sdk::output::{
    CreateIssueOutput, GetIssueOutput, LinkIssueOutput, ListIssuesOutput, LowerIssueOutput,
    PairIssueOutput, RaiseIssueOutput, UnlinkIssueOutput, UpdateIssueOutput,
};
use sqlx::SqliteConnection;

use crate::db::{Db, now};
use crate::errors::Failure;

/// 一覧の 1 ページの既定の数。
pub const DEFAULT_PAGE: i32 = 50;

/// 課題の題の長さの上（字の数。表の check と定義の `Title` と同じ）。対の課題の題には、写しの題の頭のこの字の数を入れる。
pub const TITLE_MAX: usize = 200;

/// 対の課題の題と状態を手で替えようとした時の訳。
const COUNTERPART_SOURCE: &str =
    "対の課題の題と状態は替えられません（正本は Jira・GitHub。題と状態は roster の読み直しが書く）";

/// 課題の表の欄（読む順）。SQL の字は動く時に組まず、concat! で決まった字にする。
macro_rules! columns {
    () => {
        "number, title, body, status, created_at, created_by, updated_at, updated_by, \
         raised_at, raised_by, raised_words, raised_reason, wait_kind, wait_minutes, \
         counterpart, parent, counterpart_lost_at"
    };
}

/// 課題の表の 1 行。
#[derive(sqlx::FromRow)]
pub(crate) struct Row {
    pub number: i64,
    pub title: String,
    pub body: String,
    pub status: String,
    pub created_at: String,
    pub created_by: String,
    pub updated_at: String,
    pub updated_by: String,
    pub raised_at: Option<String>,
    pub raised_by: Option<String>,
    pub raised_words: Option<String>,
    pub raised_reason: Option<String>,
    pub wait_kind: Option<String>,
    pub wait_minutes: Option<i64>,
    pub counterpart: Option<String>,
    pub parent: Option<i64>,
    pub counterpart_lost_at: Option<String>,
}

/// 結びの表の 1 行と、相手が外の課題の時の写し。
#[derive(sqlx::FromRow)]
struct LinkRow {
    issue: i64,
    target: String,
    kind: String,
    ref_tool: Option<String>,
    ref_url: Option<String>,
    ref_title: Option<String>,
    ref_state: Option<String>,
    ref_copied_at: Option<String>,
}

/// DB の時刻の字を、答えの時刻にする。
pub(crate) fn time(operation: &str, stamp: &str) -> Result<DateTime, Failure> {
    DateTime::from_str(stamp, Format::DateTime).map_err(|e| Failure::internal(operation, &e))
}

/// 写しの表の 1 行。
#[derive(sqlx::FromRow)]
struct RefRow {
    key: String,
    tool: String,
    url: String,
    title: String,
    state: String,
    copied_at: String,
}

/// 番号の字を読む（定義の形は生成した層が見てある。0 を除くのはここ）。
fn number_of(key: &str) -> Result<i64, Failure> {
    let n = LocalNumber::parse(key)
        .ok_or_else(|| Failure::invalid(format!("課題の番号の形が違います: {key}")))?;
    i64::try_from(n.get()).map_err(|_| Failure::not_found(format!("課題 {n} が在りません")))
}

pub(crate) fn key_of(number: i64) -> String {
    format!("local-{number}")
}

/// 対の外の課題の Key を読んで整える（GitHub は小文字に寄せる）。
pub(crate) fn counterpart_of(key: &str) -> Result<String, Failure> {
    ExternalKey::parse(key)
        .map(|k| k.to_string())
        .ok_or_else(|| {
            Failure::invalid(format!(
                "外の課題の Key の形が違います（ABC-12・owner/repo#12）: {key}"
            ))
        })
}

/// 写しの題の前後の空白を除き（空白だけなら 400）、写しの題と、対の課題の題（頭の [`TITLE_MAX`] 字）を返す。
pub(crate) fn copy_title(title: &str) -> Result<(String, String), Failure> {
    let copy = title_of(title)?;
    let issue = copy.chars().take(TITLE_MAX).collect();
    Ok((copy, issue))
}

/// 結びの相手の Key を読んで整える。
fn target_of(target: &str) -> Result<LinkTarget, Failure> {
    LinkTarget::parse(target).ok_or_else(|| {
        Failure::invalid(format!(
            "結ぶ相手の Key の形が違います（local-3・t-abcd・ABC-12・owner/repo#12）: {target}"
        ))
    })
}

/// 題の前後の空白を除く。空白だけなら 400。
fn title_of(title: &str) -> Result<String, Failure> {
    let title = title.trim();
    if title.is_empty() {
        return Err(Failure::invalid("題が空白だけです"));
    }
    Ok(title.to_owned())
}

/// 書く接続を 1 つ取って transaction を始める。
pub(crate) async fn begin(
    db: &Db,
    operation: &str,
) -> Result<sqlx::Transaction<'static, sqlx::Sqlite>, Failure> {
    db.write()
        .begin()
        .await
        .map_err(|e| Failure::db(operation, e))
}

pub(crate) async fn commit(
    tx: sqlx::Transaction<'static, sqlx::Sqlite>,
    operation: &str,
) -> Result<(), Failure> {
    tx.commit().await.map_err(|e| Failure::db(operation, e))
}

/// 課題の行を読む（無ければ None）。
async fn row(
    conn: &mut SqliteConnection,
    operation: &str,
    number: i64,
) -> Result<Option<Row>, Failure> {
    sqlx::query_as::<_, Row>(concat!(
        "select ",
        columns!(),
        " from issues where number = ?1"
    ))
    .bind(number)
    .fetch_optional(conn)
    .await
    .map_err(|e| Failure::db(operation, e))
}

/// 課題の行を読む（無ければ 404）。
pub(crate) async fn existing(
    conn: &mut SqliteConnection,
    operation: &str,
    number: i64,
) -> Result<Row, Failure> {
    row(conn, operation, number)
        .await?
        .ok_or_else(|| Failure::not_found(format!("課題 {} が在りません", key_of(number))))
}

/// 課題いくつかの結びを、番号ごとに読む（相手の Key と種類の順）。
async fn links(
    conn: &mut SqliteConnection,
    operation: &str,
    numbers: &[i64],
) -> Result<HashMap<i64, Vec<Link>>, Failure> {
    let numbers = serde_json::to_string(numbers).map_err(|e| Failure::internal(operation, &e))?;
    let rows = sqlx::query_as::<_, LinkRow>(
        "select l.issue, l.target, l.kind, r.tool as ref_tool, r.url as ref_url, r.title as ref_title, \
         r.state as ref_state, r.copied_at as ref_copied_at \
         from links l left join external_refs r on r.key = l.target \
         where l.issue in (select value from json_each(?1)) \
         order by l.issue, l.target, l.kind",
    )
    .bind(numbers)
    .fetch_all(conn)
    .await
    .map_err(|e| Failure::db(operation, e))?;
    let mut by_issue: HashMap<i64, Vec<Link>> = HashMap::new();
    for row in rows {
        let r#ref = match (
            row.ref_tool,
            row.ref_url,
            row.ref_title,
            row.ref_state,
            row.ref_copied_at,
        ) {
            (Some(tool), Some(url), Some(title), Some(state), Some(copied_at)) => {
                Some(ExternalRef {
                    key: row.target.clone(),
                    tool,
                    url,
                    title,
                    state,
                    copied_at: time(operation, &copied_at)?,
                })
            }
            _ => None,
        };
        by_issue.entry(row.issue).or_default().push(Link {
            target: row.target,
            kind: row.kind,
            r#ref,
        });
    }
    Ok(by_issue)
}

/// その外の課題の対の課題の番号（無ければ None）。
pub(crate) async fn paired(
    conn: &mut SqliteConnection,
    operation: &str,
    counterpart: &str,
) -> Result<Option<i64>, Failure> {
    sqlx::query_scalar("select number from issues where counterpart = ?1")
        .bind(counterpart)
        .fetch_optional(conn)
        .await
        .map_err(|e| Failure::db(operation, e))
}

/// 対の重なりの誤り（`key` は在る課題）。
pub(crate) fn already_paired(counterpart: &str, number: i64) -> Failure {
    let key = key_of(number);
    Failure::conflict(format!("{counterpart} の対は、もう {key} が在ります"), key)
}

/// 親にできるかを見る（在る課題で、`child` 自身でも、`child` を祖先に持つ課題でもない）。どれも外れれば 400。
async fn check_parent(
    conn: &mut SqliteConnection,
    operation: &str,
    child: Option<i64>,
    parent: i64,
) -> Result<(), Failure> {
    if row(conn, operation, parent).await?.is_none() {
        return Err(Failure::invalid(format!(
            "親の課題 {} が在りません",
            key_of(parent)
        )));
    }
    let Some(child) = child else {
        return Ok(());
    };
    if child == parent {
        return Err(Failure::invalid("課題を自分の親にはできません"));
    }
    // 親から上へたどる（union なので、前から輪が在っても止まる）。
    let looped: bool = sqlx::query_scalar(
        "with recursive up(n) as (select ?1 union select i.parent from issues i join up on i.number = up.n \
         where i.parent is not null) select exists (select 1 from up where n = ?2)",
    )
    .bind(parent)
    .bind(child)
    .fetch_one(conn)
    .await
    .map_err(|e| Failure::db(operation, e))?;
    if looped {
        return Err(Failure::invalid(format!(
            "{} は {} の子孫なので、親にできません（輪になる）",
            key_of(parent),
            key_of(child)
        )));
    }
    Ok(())
}

/// 対の外の課題の写しを、Key ごとに読む。
async fn counterpart_refs(
    conn: &mut SqliteConnection,
    operation: &str,
    rows: &[&Row],
) -> Result<HashMap<String, ExternalRef>, Failure> {
    let keys: Vec<&str> = rows
        .iter()
        .filter_map(|r| r.counterpart.as_deref())
        .collect();
    if keys.is_empty() {
        return Ok(HashMap::new());
    }
    let keys = serde_json::to_string(&keys).map_err(|e| Failure::internal(operation, &e))?;
    let rows = sqlx::query_as::<_, RefRow>(
        "select key, tool, url, title, state, copied_at from external_refs \
         where key in (select value from json_each(?1))",
    )
    .bind(keys)
    .fetch_all(conn)
    .await
    .map_err(|e| Failure::db(operation, e))?;
    rows.into_iter()
        .map(|r| {
            Ok((
                r.key.clone(),
                ExternalRef {
                    copied_at: time(operation, &r.copied_at)?,
                    key: r.key,
                    tool: r.tool,
                    url: r.url,
                    title: r.title,
                    state: r.state,
                },
            ))
        })
        .collect()
}

/// 行の対と親の欄（対の Key・写し・読めない印の時刻・親の番号）。
struct Pairing {
    counterpart: Option<String>,
    counterpart_ref: Option<ExternalRef>,
    counterpart_lost_at: Option<DateTime>,
    parent: Option<String>,
}

fn pairing(
    operation: &str,
    row: &Row,
    refs: &mut HashMap<String, ExternalRef>,
) -> Result<Pairing, Failure> {
    Ok(Pairing {
        counterpart: row.counterpart.clone(),
        counterpart_ref: row.counterpart.as_deref().and_then(|k| refs.remove(k)),
        counterpart_lost_at: row
            .counterpart_lost_at
            .as_deref()
            .map(|at| time(operation, at))
            .transpose()?,
        parent: row.parent.map(key_of),
    })
}

/// 行の上げた印と待ち。
fn raise_and_wait(
    operation: &str,
    row: &Row,
) -> Result<(Option<Raise>, Option<ExpectedWait>), Failure> {
    let raised = match (&row.raised_at, &row.raised_by, &row.raised_words) {
        (Some(at), Some(by), Some(words)) => Some(Raise {
            at: time(operation, at)?,
            by: by.clone(),
            words: words.clone(),
            reason: row.raised_reason.clone(),
        }),
        _ => None,
    };
    let wait = match (&row.wait_kind, row.wait_minutes) {
        (Some(kind), Some(minutes)) => Some(ExpectedWait {
            kind: kind.clone(),
            minutes: i32::try_from(minutes).map_err(|e| Failure::internal(operation, &e))?,
        }),
        _ => None,
    };
    Ok((raised, wait))
}

/// 行を本文つきの課題にする。
fn issue(operation: &str, row: Row, links: Vec<Link>, pairing: Pairing) -> Result<Issue, Failure> {
    let (raised, expected_wait) = raise_and_wait(operation, &row)?;
    Ok(Issue {
        counterpart: pairing.counterpart,
        counterpart_ref: pairing.counterpart_ref,
        counterpart_lost_at: pairing.counterpart_lost_at,
        parent: pairing.parent,
        key: key_of(row.number),
        created_at: time(operation, &row.created_at)?,
        updated_at: time(operation, &row.updated_at)?,
        title: row.title,
        body: row.body,
        status: row.status,
        created_by: row.created_by,
        updated_by: row.updated_by,
        raised,
        expected_wait,
        links,
    })
}

/// 行を一覧の課題にする（本文は無い）。
fn summary(
    operation: &str,
    row: Row,
    links: Vec<Link>,
    pairing: Pairing,
) -> Result<IssueSummary, Failure> {
    let (raised, expected_wait) = raise_and_wait(operation, &row)?;
    Ok(IssueSummary {
        counterpart: pairing.counterpart,
        counterpart_ref: pairing.counterpart_ref,
        counterpart_lost_at: pairing.counterpart_lost_at,
        parent: pairing.parent,
        key: key_of(row.number),
        created_at: time(operation, &row.created_at)?,
        updated_at: time(operation, &row.updated_at)?,
        title: row.title,
        status: row.status,
        created_by: row.created_by,
        updated_by: row.updated_by,
        raised,
        expected_wait,
        links,
    })
}

/// 課題 1 つを、結びと写し（結びの相手と対の）つきで読む（無ければ 404）。
pub(crate) async fn load(
    conn: &mut SqliteConnection,
    operation: &str,
    number: i64,
) -> Result<Issue, Failure> {
    let row = existing(conn, operation, number).await?;
    let mut links = links(conn, operation, &[number]).await?;
    let mut refs = counterpart_refs(conn, operation, &[&row]).await?;
    let pairing = pairing(operation, &row, &mut refs)?;
    issue(
        operation,
        row,
        links.remove(&number).unwrap_or_default(),
        pairing,
    )
}

/// 変えた時刻と人を新しくする。
async fn touch(
    conn: &mut SqliteConnection,
    operation: &str,
    number: i64,
    actor: &str,
) -> Result<(), Failure> {
    sqlx::query("update issues set updated_at = ?1, updated_by = ?2 where number = ?3")
        .bind(now())
        .bind(actor)
        .bind(number)
        .execute(conn)
        .await
        .map_err(|e| Failure::db(operation, e))?;
    Ok(())
}

pub async fn create_issue(
    db: Arc<Db>,
    input: CreateIssueInput,
) -> Result<CreateIssueOutput, CreateIssueError> {
    const OP: &str = "CreateIssue";
    let title = title_of(&input.title)?;
    let counterpart = input
        .counterpart
        .as_deref()
        .map(counterpart_of)
        .transpose()?;
    let parent = input.parent.as_deref().map(number_of).transpose()?;
    let at = now();
    let mut tx = begin(&db, OP).await?;
    if let Some(counterpart) = &counterpart
        && let Some(other) = paired(&mut tx, OP, counterpart).await?
    {
        return Err(already_paired(counterpart, other).into());
    }
    if let Some(parent) = parent {
        check_parent(&mut tx, OP, None, parent).await?;
    }
    let number: i64 = sqlx::query_scalar(
        "insert into issues (title, body, status, created_at, created_by, updated_at, updated_by, wait_kind, wait_minutes, \
         counterpart, parent) values (?1, ?2, ?3, ?4, ?5, ?4, ?5, ?6, ?7, ?8, ?9) returning number",
    )
    .bind(&title)
    .bind(input.body.as_deref().unwrap_or(""))
    .bind(input.status.as_deref().unwrap_or("todo"))
    .bind(&at)
    .bind(&input.actor)
    .bind(input.expected_wait.as_ref().map(|w| w.kind.clone()))
    .bind(input.expected_wait.as_ref().map(|w| i64::from(w.minutes)))
    .bind(counterpart.as_deref())
    .bind(parent)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| Failure::db(OP, e))?;
    let issue = load(&mut tx, OP, number).await?;
    commit(tx, OP).await?;
    Ok(CreateIssueOutput { issue })
}

pub async fn get_issue(db: Arc<Db>, input: GetIssueInput) -> Result<GetIssueOutput, GetIssueError> {
    const OP: &str = "GetIssue";
    let number = number_of(&input.key)?;
    let mut conn = db.read().acquire().await.map_err(|e| Failure::db(OP, e))?;
    Ok(GetIssueOutput {
        issue: load(&mut conn, OP, number).await?,
    })
}

/// 一覧のページの印（前のページの終わりの課題の並びの鍵）。
enum Cursor {
    /// 上げた印のある課題（上げた時刻・番号）。
    Raised(String, i64),
    /// 上げた印の無い課題（番号）。
    Plain(i64),
}

impl Cursor {
    fn of(row: &Row) -> Cursor {
        match &row.raised_at {
            Some(at) => Cursor::Raised(at.clone(), row.number),
            None => Cursor::Plain(row.number),
        }
    }

    fn token(&self) -> String {
        match self {
            Cursor::Raised(at, n) => format!("r:{at}:{n}"),
            Cursor::Plain(n) => format!("n:{n}"),
        }
    }

    fn parse(token: &str) -> Option<Cursor> {
        let number = |s: &str| s.parse::<i64>().ok().filter(|n| *n > 0);
        if let Some(rest) = token.strip_prefix("n:") {
            return number(rest).map(Cursor::Plain);
        }
        let rest = token.strip_prefix("r:")?;
        let (at, n) = rest.rsplit_once(':')?;
        // DB の時刻の字（24 字・UTC）だけを受ける。
        (at.len() == 24 && at.ends_with('Z')).then_some(())?;
        Some(Cursor::Raised(at.to_owned(), number(n)?))
    }
}

pub async fn list_issues(
    db: Arc<Db>,
    input: ListIssuesInput,
) -> Result<ListIssuesOutput, ListIssuesError> {
    const OP: &str = "ListIssues";
    let target = input
        .linked_to
        .as_deref()
        .map(target_of)
        .transpose()?
        .map(|t| t.to_string());
    let parent = input.parent.as_deref().map(number_of).transpose()?;
    let counterpart = input
        .counterpart
        .as_deref()
        .map(counterpart_of)
        .transpose()?;
    let cursor = match input.next_token.as_deref() {
        Some(token) => {
            Some(Cursor::parse(token).ok_or_else(|| Failure::invalid("nextToken を読めません"))?)
        }
        None => None,
    };
    let (mode, at, after) = match &cursor {
        Some(Cursor::Raised(at, n)) => (Some("r"), Some(at.clone()), Some(*n)),
        Some(Cursor::Plain(n)) => (Some("n"), None, Some(*n)),
        None => (None, None, None),
    };
    let page = i64::from(input.max_results.unwrap_or(DEFAULT_PAGE));
    let mut conn = db.read().acquire().await.map_err(|e| Failure::db(OP, e))?;
    let mut rows = sqlx::query_as::<_, Row>(concat!(
        "select ",
        columns!(),
        " from issues i \
         where (?1 is null or i.status = ?1) \
           and (?2 is null or exists (select 1 from links l where l.issue = i.number and l.target = ?2)) \
           and (case ?3 \
                  when 'r' then (i.raised_at is not null and (i.raised_at < ?4 or (i.raised_at = ?4 and i.number < ?5))) \
                                or i.raised_at is null \
                  when 'n' then i.raised_at is null and i.number > ?5 \
                  else 1 end) \
           and (?7 is null or i.parent = ?7) \
           and (?8 is null or i.counterpart = ?8) \
           and (?9 is null or (i.counterpart is not null) = ?9) \
         order by i.raised_at is null, i.raised_at desc, \
                  case when i.raised_at is null then i.number end asc, i.number desc \
         limit ?6"
    ))
    .bind(input.status.as_deref())
    .bind(target.as_deref())
    .bind(mode)
    .bind(at)
    .bind(after)
    .bind(page + 1)
    .bind(parent)
    .bind(counterpart.as_deref())
    .bind(input.has_counterpart)
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| Failure::db(OP, e))?;
    let next_token = if rows.len() as i64 > page {
        rows.truncate(page as usize);
        rows.last().map(|row| Cursor::of(row).token())
    } else {
        None
    };
    let numbers: Vec<i64> = rows.iter().map(|row| row.number).collect();
    let mut links = links(&mut conn, OP, &numbers).await?;
    let mut refs = counterpart_refs(&mut conn, OP, &rows.iter().collect::<Vec<_>>()).await?;
    let issues = rows
        .into_iter()
        .map(|row| {
            let l = links.remove(&row.number).unwrap_or_default();
            let p = pairing(OP, &row, &mut refs)?;
            summary(OP, row, l, p)
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ListIssuesOutput { issues, next_token })
}

pub async fn update_issue(
    db: Arc<Db>,
    input: UpdateIssueInput,
) -> Result<UpdateIssueOutput, UpdateIssueError> {
    const OP: &str = "UpdateIssue";
    let number = number_of(&input.key)?;
    let clear = input.clear_expected_wait.unwrap_or(false);
    if clear && input.expected_wait.is_some() {
        return Err(
            Failure::invalid("expectedWait と clearExpectedWait は一緒に送れません").into(),
        );
    }
    let clear_parent = input.clear_parent.unwrap_or(false);
    if clear_parent && input.parent.is_some() {
        return Err(Failure::invalid("parent と clearParent は一緒に送れません").into());
    }
    if input.title.is_none()
        && input.body.is_none()
        && input.status.is_none()
        && input.expected_wait.is_none()
        && !clear
        && input.parent.is_none()
        && !clear_parent
        && input.note.is_none()
    {
        return Err(Failure::invalid(
            "変える欄がありません（title・body・status・expectedWait・clearExpectedWait・parent・clearParent・note）",
        )
        .into());
    }
    let title = input.title.as_deref().map(title_of).transpose()?;
    let parent = input.parent.as_deref().map(number_of).transpose()?;
    let at = now();
    let mut tx = begin(&db, OP).await?;
    let mut current = existing(&mut tx, OP, number).await?;
    // 対の課題の題と状態は替えない。読めない印の付いた対だけ、訳（note）を添えて済みにできる。
    let closing_lost = current.counterpart.is_some()
        && current.counterpart_lost_at.is_some()
        && input.status.as_deref() == Some("done");
    if current.counterpart.is_some() {
        if title.is_some() || (input.status.is_some() && !closing_lost) {
            return Err(Failure::invalid(COUNTERPART_SOURCE).into());
        }
        if closing_lost && input.note.is_none() {
            return Err(
                Failure::invalid("読めない対を done にするには、訳（note）を添えます").into(),
            );
        }
    }
    if input.note.is_some() && !closing_lost {
        return Err(
            Failure::invalid("note は、読めない印の付いた対を done にする時だけ送ります").into(),
        );
    }
    if let Some(parent) = parent {
        check_parent(&mut tx, OP, Some(number), parent).await?;
        current.parent = Some(parent);
    } else if clear_parent {
        current.parent = None;
    }
    if let Some(title) = title {
        current.title = title;
    }
    if let Some(body) = input.body {
        current.body = body;
    }
    if let Some(note) = input.note {
        // 訳は本文の終わりに 1 行足す（本文を替える欄と一緒なら、替えた本文の終わり）。
        let line = format!("済みにした訳（{}・{at}）: {note}", input.actor);
        current.body = match current.body.as_str() {
            "" => line,
            body if body.ends_with('\n') => format!("{body}\n{line}"),
            body => format!("{body}\n\n{line}"),
        };
    }
    if let Some(status) = input.status {
        current.status = status;
    }
    if let Some(wait) = input.expected_wait {
        current.wait_kind = Some(wait.kind);
        current.wait_minutes = Some(i64::from(wait.minutes));
    } else if clear {
        current.wait_kind = None;
        current.wait_minutes = None;
    }
    sqlx::query(
        "update issues set title = ?1, body = ?2, status = ?3, wait_kind = ?4, wait_minutes = ?5, \
         updated_at = ?6, updated_by = ?7, parent = ?8 where number = ?9",
    )
    .bind(&current.title)
    .bind(&current.body)
    .bind(&current.status)
    .bind(&current.wait_kind)
    .bind(current.wait_minutes)
    .bind(&at)
    .bind(&input.actor)
    .bind(current.parent)
    .bind(number)
    .execute(&mut *tx)
    .await
    .map_err(|e| Failure::db(OP, e))?;
    let issue = load(&mut tx, OP, number).await?;
    commit(tx, OP).await?;
    Ok(UpdateIssueOutput { issue })
}

pub async fn link_issue(
    db: Arc<Db>,
    input: LinkIssueInput,
) -> Result<LinkIssueOutput, LinkIssueError> {
    const OP: &str = "LinkIssue";
    let number = number_of(&input.key)?;
    let target = target_of(&input.target)?;
    let mut tx = begin(&db, OP).await?;
    existing(&mut tx, OP, number).await?;
    if let LinkTarget::Local(other) = &target {
        if input.kind == "part_of" {
            return Err(Failure::invalid(
                "ローカルの課題どうしは part_of で結びません（親（parent）を使う）",
            )
            .into());
        }
        let other = i64::try_from(other.get()).unwrap_or(i64::MAX);
        if other == number {
            return Err(Failure::invalid("課題を自分に結ぶことはできません").into());
        }
        existing(&mut tx, OP, other).await?;
    }
    let added = sqlx::query(
        "insert into links (issue, target, kind, created_at, created_by) values (?1, ?2, ?3, ?4, ?5) \
         on conflict do nothing",
    )
    .bind(number)
    .bind(target.to_string())
    .bind(&input.kind)
    .bind(now())
    .bind(&input.actor)
    .execute(&mut *tx)
    .await
    .map_err(|e| Failure::db(OP, e))?;
    if added.rows_affected() > 0 {
        touch(&mut tx, OP, number, &input.actor).await?;
    }
    let issue = load(&mut tx, OP, number).await?;
    commit(tx, OP).await?;
    Ok(LinkIssueOutput { issue })
}

pub async fn unlink_issue(
    db: Arc<Db>,
    input: UnlinkIssueInput,
) -> Result<UnlinkIssueOutput, UnlinkIssueError> {
    const OP: &str = "UnlinkIssue";
    let number = number_of(&input.key)?;
    let target = target_of(&input.target)?.to_string();
    let mut tx = begin(&db, OP).await?;
    existing(&mut tx, OP, number).await?;
    let removed = sqlx::query("delete from links where issue = ?1 and target = ?2 and kind = ?3")
        .bind(number)
        .bind(&target)
        .bind(&input.kind)
        .execute(&mut *tx)
        .await
        .map_err(|e| Failure::db(OP, e))?;
    if removed.rows_affected() == 0 {
        return Err(Failure::not_found(format!(
            "{} から {target} への結び（{}）が在りません",
            key_of(number),
            input.kind
        ))
        .into());
    }
    touch(&mut tx, OP, number, &input.actor).await?;
    let issue = load(&mut tx, OP, number).await?;
    commit(tx, OP).await?;
    Ok(UnlinkIssueOutput { issue })
}

pub async fn raise_issue(
    db: Arc<Db>,
    input: RaiseIssueInput,
) -> Result<RaiseIssueOutput, RaiseIssueError> {
    const OP: &str = "RaiseIssue";
    let number = number_of(&input.key)?;
    let at = now();
    let mut tx = begin(&db, OP).await?;
    existing(&mut tx, OP, number).await?;
    sqlx::query(
        "update issues set raised_at = ?1, raised_by = ?2, raised_words = ?3, raised_reason = ?4, \
         updated_at = ?1, updated_by = ?2 where number = ?5",
    )
    .bind(&at)
    .bind(&input.actor)
    .bind(&input.words)
    .bind(input.reason.as_deref())
    .bind(number)
    .execute(&mut *tx)
    .await
    .map_err(|e| Failure::db(OP, e))?;
    let issue = load(&mut tx, OP, number).await?;
    commit(tx, OP).await?;
    Ok(RaiseIssueOutput { issue })
}

pub async fn lower_issue(
    db: Arc<Db>,
    input: LowerIssueInput,
) -> Result<LowerIssueOutput, LowerIssueError> {
    const OP: &str = "LowerIssue";
    let number = number_of(&input.key)?;
    let mut tx = begin(&db, OP).await?;
    let current = existing(&mut tx, OP, number).await?;
    if current.raised_at.is_some() {
        sqlx::query(
            "update issues set raised_at = null, raised_by = null, raised_words = null, raised_reason = null, \
             updated_at = ?1, updated_by = ?2 where number = ?3",
        )
        .bind(now())
        .bind(&input.actor)
        .bind(number)
        .execute(&mut *tx)
        .await
        .map_err(|e| Failure::db(OP, e))?;
    }
    let issue = load(&mut tx, OP, number).await?;
    commit(tx, OP).await?;
    Ok(LowerIssueOutput { issue })
}

pub async fn pair_issue(
    db: Arc<Db>,
    input: PairIssueInput,
) -> Result<PairIssueOutput, PairIssueError> {
    const OP: &str = "PairIssue";
    let number = number_of(&input.key)?;
    let counterpart = counterpart_of(&input.counterpart)?;
    let (_, title) = copy_title(&input.title)?;
    let mut tx = begin(&db, OP).await?;
    let current = existing(&mut tx, OP, number).await?;
    if let Some(had) = current.counterpart.as_deref()
        && had != counterpart
    {
        let key = key_of(number);
        return Err(Failure::conflict(format!("{key} は、もう {had} の対です"), key).into());
    }
    if let Some(other) = paired(&mut tx, OP, &counterpart).await?
        && other != number
    {
        return Err(already_paired(&counterpart, other).into());
    }
    // 同じ対・同じ題なら替えない（送り直しても同じ形）。
    if current.counterpart.as_deref() != Some(counterpart.as_str()) || current.title != title {
        sqlx::query(
            "update issues set counterpart = ?1, title = ?2, updated_at = ?3, updated_by = ?4 where number = ?5",
        )
        .bind(&counterpart)
        .bind(&title)
        .bind(now())
        .bind(&input.actor)
        .bind(number)
        .execute(&mut *tx)
        .await
        .map_err(|e| Failure::db(OP, e))?;
    }
    let issue = load(&mut tx, OP, number).await?;
    commit(tx, OP).await?;
    Ok(PairIssueOutput { issue })
}
