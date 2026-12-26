//! 課題の操作: 足す・読む・一覧・変える・結ぶ・外す・上げる・下げる。
//!
//! - 番号は DB が採る（AUTOINCREMENT。書く接続は 1 本なので、同時に足しても重ならない）。
//! - 一覧の並び: 上げた印のある課題を上げた時刻の新しい順（同じ時刻は番号の大きい順）に頭へ、残りを番号の小さい順。
//!   次のページの印は、前のページの終わりの課題の並びの鍵（`r:<上げた時刻>:<番号>` か `n:<番号>`）。
//! - 結びの相手の Key は core の [`LinkTarget`] で読んで整えた形で持つ（GitHub は小文字に寄せる）。外の課題の写しは、
//!   同じ形の Key で引く（[`crate::refs`] も同じ形で入れる）。
use std::collections::HashMap;
use std::sync::Arc;

use aws_smithy_types::DateTime;
use aws_smithy_types::date_time::Format;
use local_issues_core::key::{LinkTarget, LocalNumber};
use local_issues_sdk::error::{
    CreateIssueError, GetIssueError, LinkIssueError, ListIssuesError, LowerIssueError,
    RaiseIssueError, UnlinkIssueError, UpdateIssueError,
};
use local_issues_sdk::input::{
    CreateIssueInput, GetIssueInput, LinkIssueInput, ListIssuesInput, LowerIssueInput,
    RaiseIssueInput, UnlinkIssueInput, UpdateIssueInput,
};
use local_issues_sdk::model::{ExpectedWait, ExternalRef, Issue, IssueSummary, Link, Raise};
use local_issues_sdk::output::{
    CreateIssueOutput, GetIssueOutput, LinkIssueOutput, ListIssuesOutput, LowerIssueOutput,
    RaiseIssueOutput, UnlinkIssueOutput, UpdateIssueOutput,
};
use sqlx::SqliteConnection;

use crate::db::{Db, now};
use crate::errors::Failure;

/// 一覧の 1 ページの既定の数。
pub const DEFAULT_PAGE: i32 = 50;

/// 課題の表の欄（読む順）。SQL の字は動く時に組まず、concat! で決まった字にする。
macro_rules! columns {
    () => {
        "number, title, body, status, created_at, created_by, updated_at, updated_by, \
         raised_at, raised_by, raised_words, raised_reason, wait_kind, wait_minutes"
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

/// 番号の字を読む（定義の形は生成した層が見てある。0 を除くのはここ）。
fn number_of(key: &str) -> Result<i64, Failure> {
    let n = LocalNumber::parse(key)
        .ok_or_else(|| Failure::invalid(format!("課題の番号の形が違います: {key}")))?;
    i64::try_from(n.get()).map_err(|_| Failure::not_found(format!("課題 {n} が在りません")))
}

fn key_of(number: i64) -> String {
    format!("local-{number}")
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
async fn begin(
    db: &Db,
    operation: &str,
) -> Result<sqlx::Transaction<'static, sqlx::Sqlite>, Failure> {
    db.write()
        .begin()
        .await
        .map_err(|e| Failure::db(operation, e))
}

async fn commit(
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
async fn existing(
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
fn issue(operation: &str, row: Row, links: Vec<Link>) -> Result<Issue, Failure> {
    let (raised, expected_wait) = raise_and_wait(operation, &row)?;
    Ok(Issue {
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
fn summary(operation: &str, row: Row, links: Vec<Link>) -> Result<IssueSummary, Failure> {
    let (raised, expected_wait) = raise_and_wait(operation, &row)?;
    Ok(IssueSummary {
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

/// 課題 1 つを、結びと写しつきで読む（無ければ 404）。
async fn load(conn: &mut SqliteConnection, operation: &str, number: i64) -> Result<Issue, Failure> {
    let row = existing(conn, operation, number).await?;
    let mut links = links(conn, operation, &[number]).await?;
    issue(operation, row, links.remove(&number).unwrap_or_default())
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
    let at = now();
    let mut tx = begin(&db, OP).await?;
    let number: i64 = sqlx::query_scalar(
        "insert into issues (title, body, status, created_at, created_by, updated_at, updated_by, wait_kind, wait_minutes) \
         values (?1, ?2, ?3, ?4, ?5, ?4, ?5, ?6, ?7) returning number",
    )
    .bind(&title)
    .bind(input.body.as_deref().unwrap_or(""))
    .bind(input.status.as_deref().unwrap_or("todo"))
    .bind(&at)
    .bind(&input.actor)
    .bind(input.expected_wait.as_ref().map(|w| w.kind.clone()))
    .bind(input.expected_wait.as_ref().map(|w| i64::from(w.minutes)))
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
    let issues = rows
        .into_iter()
        .map(|row| {
            let l = links.remove(&row.number).unwrap_or_default();
            summary(OP, row, l)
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
    if input.title.is_none()
        && input.body.is_none()
        && input.status.is_none()
        && input.expected_wait.is_none()
        && !clear
    {
        return Err(Failure::invalid(
            "変える欄がありません（title・body・status・expectedWait・clearExpectedWait）",
        )
        .into());
    }
    let title = input.title.as_deref().map(title_of).transpose()?;
    let mut tx = begin(&db, OP).await?;
    let mut current = existing(&mut tx, OP, number).await?;
    if let Some(title) = title {
        current.title = title;
    }
    if let Some(body) = input.body {
        current.body = body;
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
         updated_at = ?6, updated_by = ?7 where number = ?8",
    )
    .bind(&current.title)
    .bind(&current.body)
    .bind(&current.status)
    .bind(&current.wait_kind)
    .bind(current.wait_minutes)
    .bind(now())
    .bind(&input.actor)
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
