//! ローカルの課題の番号と、結ぶ相手の Key の読み。
//!
//! - ローカルの課題の番号は `local-12` の形。読む時は大文字・小文字を問わず、出す時はいつも小文字にする
//!   （大文字の `LOCAL-12` は Jira の Key の形 `ABC-12` に当たり、roster が Jira へ回すため）。
//!   同じ訳で、Jira の project `LOCAL` の課題は外の課題として読まない（`LOCAL-12` は、どの入口でもローカルの課題）。
//! - 外の課題の Key は、Jira の `ABC-12` と GitHub の `owner/repo#12`。GitHub の owner と repo は大文字・小文字を
//!   分けないので、小文字に寄せて持つ（`Org/Repo#1` と `org/repo#1` を同じ課題にする）。owner には `_` も許す
//!   （GitHub の Enterprise Managed Users の利用者の名は `name_shortcode` の形で、その人の repo の課題も結べるように）。
//! - roster の課題の Key は `t-` と英小文字・数字 4 字（roster の `t-` の形と同じ）。

use std::fmt;

/// ローカルの課題の番号の頭（出す時の形）。
pub const LOCAL_PREFIX: &str = "local-";

/// ローカルの課題の番号（1 から）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LocalNumber(u64);

impl LocalNumber {
    /// 数から作る。0 は番号にしない。
    pub fn new(n: u64) -> Option<Self> {
        (n > 0).then_some(Self(n))
    }

    /// 番号の数。
    pub fn get(self) -> u64 {
        self.0
    }

    /// `local-12` を読む。頭は大文字・小文字を問わない。数は頭に 0 の無い 1 以上の 10 進だけ。
    pub fn parse(s: &str) -> Option<Self> {
        let head = s.get(..LOCAL_PREFIX.len())?;
        if !head.eq_ignore_ascii_case(LOCAL_PREFIX) {
            return None;
        }
        Self::new(decimal(&s[LOCAL_PREFIX.len()..])?)
    }
}

impl fmt::Display for LocalNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{LOCAL_PREFIX}{}", self.0)
    }
}

/// 外の課題の Key。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ExternalKey {
    /// Jira の課題（`ABC-12`。project の Key は大文字で始まり、大文字と数字だけ）。
    Jira { project: String, number: u64 },
    /// GitHub の Issue か PR（`owner/repo#12`。owner と repo は小文字に寄せて持つ）。
    GitHub {
        owner: String,
        repo: String,
        number: u64,
    },
}

impl ExternalKey {
    /// Jira か GitHub の Key を読む。どちらでもなければ None。
    pub fn parse(s: &str) -> Option<Self> {
        Self::parse_github(s).or_else(|| Self::parse_jira(s))
    }

    fn parse_jira(s: &str) -> Option<Self> {
        let (project, number) = s.rsplit_once('-')?;
        let mut chars = project.chars();
        let first = chars.next()?;
        let rest_ok = chars.clone().count() >= 1
            && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
        if !first.is_ascii_uppercase() || !rest_ok || project == "LOCAL" {
            return None;
        }
        Some(Self::Jira {
            project: project.to_owned(),
            number: decimal(number)?,
        })
    }

    fn parse_github(s: &str) -> Option<Self> {
        let (path, number) = s.rsplit_once('#')?;
        let (owner, repo) = path.split_once('/')?;
        if !github_owner(owner) || !github_repo(repo) {
            return None;
        }
        Some(Self::GitHub {
            owner: owner.to_ascii_lowercase(),
            repo: repo.to_ascii_lowercase(),
            number: decimal(number)?,
        })
    }
}

impl fmt::Display for ExternalKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Jira { project, number } => write!(f, "{project}-{number}"),
            Self::GitHub {
                owner,
                repo,
                number,
            } => write!(f, "{owner}/{repo}#{number}"),
        }
    }
}

/// 結ぶ相手（ローカルの課題・外の課題・roster の課題）。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum LinkTarget {
    /// 別のローカルの課題。
    Local(LocalNumber),
    /// Jira か GitHub の課題。
    External(ExternalKey),
    /// roster の課題（`t-` と英小文字・数字 4 字）。
    Roster(String),
}

impl LinkTarget {
    /// 相手の Key を読む。ローカルの番号・roster の Key・外の課題の Key の順に見る。
    pub fn parse(s: &str) -> Option<Self> {
        if let Some(n) = LocalNumber::parse(s) {
            return Some(Self::Local(n));
        }
        if roster_key(s) {
            return Some(Self::Roster(s.to_owned()));
        }
        ExternalKey::parse(s).map(Self::External)
    }
}

impl fmt::Display for LinkTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Local(n) => n.fmt(f),
            Self::External(k) => k.fmt(f),
            Self::Roster(k) => f.write_str(k),
        }
    }
}

/// 頭に 0 の無い 1 以上の 10 進の数を読む。
fn decimal(s: &str) -> Option<u64> {
    if s.is_empty() || s.starts_with('0') || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// 字の中の `local-<数>` を、出た順に拾う（大文字・小文字を問わない。在る課題かは見ない）。
/// 前と後ろが英字・数字の所（`xlocal-1`・`local-1a` など）は番号の字と見ない。`-`・`_`・`.`・`/` は区切りと見て拾う
/// （branch・file・見出しの名に入れた形 `local-12-fix`・`fix-local-12`・`notes_local-5.md` も、外へ写した番号として当てる）。
/// 外へ出す字がローカルの課題を写していないかを当てるのに使う。
pub fn find_local_numbers(text: &str) -> Vec<LocalNumber> {
    let bytes = text.as_bytes();
    let word = |b: u8| b.is_ascii_alphanumeric();
    let mut found = Vec::new();
    let mut i = 0;
    while i + LOCAL_PREFIX.len() < bytes.len() {
        let head = &bytes[i..i + LOCAL_PREFIX.len()];
        if !head.eq_ignore_ascii_case(LOCAL_PREFIX.as_bytes()) || (i > 0 && word(bytes[i - 1])) {
            i += 1;
            continue;
        }
        let start = i + LOCAL_PREFIX.len();
        let end = start
            + bytes[start..]
                .iter()
                .take_while(|b| b.is_ascii_digit())
                .count();
        let tail_ok = end == bytes.len() || !word(bytes[end]);
        // 数の字は ASCII なので、start..end は字の境。
        if end > start
            && tail_ok
            && let Some(n) = decimal(&text[start..end]).and_then(LocalNumber::new)
        {
            found.push(n);
        }
        i = end.max(i + 1);
    }
    found
}

/// GitHub の owner の名か（英数字と - と _。頭と終わりは - でない。39 字まで）。会社の owner の一覧の名を確かめるのに使う。
pub fn is_github_owner(s: &str) -> bool {
    github_owner(s)
}

/// GitHub の owner の名（英数字と - と _。頭と終わりは - でない。39 字まで。_ は Enterprise Managed Users の利用者の名）。
fn github_owner(s: &str) -> bool {
    (1..=39).contains(&s.len())
        && !s.starts_with('-')
        && !s.ends_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// GitHub の repo の名（英数字と . _ -。100 字まで。`.` と `..` は名にならない）。
fn github_repo(s: &str) -> bool {
    (1..=100).contains(&s.len())
        && s != "."
        && s != ".."
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// roster の課題の Key（`t-` と英小文字・数字 4 字）。
fn roster_key(s: &str) -> bool {
    s.len() == 6
        && s.starts_with("t-")
        && s[2..]
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbers(text: &str) -> Vec<u64> {
        find_local_numbers(text)
            .into_iter()
            .map(LocalNumber::get)
            .collect()
    }

    #[test]
    fn find_local_numbers_reads_any_case() {
        assert_eq!(numbers("see local-1 and LOCAL-23, Local-4."), [1, 23, 4]);
        assert_eq!(numbers("local-7"), [7]);
        assert_eq!(numbers("（local-8）を見る"), [8]);
        assert_eq!(numbers("`local-9`"), [9]);
    }

    #[test]
    fn find_local_numbers_reads_names() {
        assert_eq!(
            numbers("local-12-fix-login fix-local-13 notes_local-5.md a-local-6 feature/LOCAL-7"),
            [12, 13, 5, 6, 7]
        );
        assert_eq!(numbers("local-12-3"), [12]);
    }

    #[test]
    fn find_local_numbers_skips_other_words() {
        assert!(numbers("xlocal-1 local-1a local-0 local-01 local- 9local-2").is_empty());
        assert!(numbers("").is_empty());
        assert!(numbers("local").is_empty());
    }

    #[test]
    fn local_number_reads_any_case_and_prints_lowercase() {
        assert_eq!(LocalNumber::parse("local-12").map(|n| n.get()), Some(12));
        assert_eq!(
            LocalNumber::parse("LOCAL-12").map(|n| n.to_string()),
            Some("local-12".into())
        );
        assert_eq!(
            LocalNumber::parse("Local-7").map(|n| n.to_string()),
            Some("local-7".into())
        );
    }

    #[test]
    fn local_number_rejects_bad_numbers() {
        for s in [
            "local-0",
            "local-012",
            "local-",
            "local-1a",
            "local--1",
            "locale-1",
            "lo",
            "local-١",
            "local-18446744073709551616",
        ] {
            assert_eq!(LocalNumber::parse(s), None, "{s}");
        }
        assert_eq!(LocalNumber::new(0), None);
    }

    #[test]
    fn jira_key_is_uppercase_only() {
        assert_eq!(
            ExternalKey::parse("EXAMPLE-119"),
            Some(ExternalKey::Jira {
                project: "EXAMPLE".into(),
                number: 119
            })
        );
        assert_eq!(
            ExternalKey::parse("SAMPLE2-8").map(|k| k.to_string()),
            Some("SAMPLE2-8".into())
        );
        for s in [
            "example-119",
            "E-1",
            "1E-2",
            "EXAMPLE-0",
            "EXAMPLE-",
            "EXAMPLE-01",
            "EXAMPLE-18446744073709551616",
        ] {
            assert_eq!(ExternalKey::parse(s), None, "{s}");
        }
    }

    #[test]
    fn local_is_never_a_jira_project() {
        assert_eq!(ExternalKey::parse("LOCAL-12"), None);
        assert_eq!(
            LinkTarget::parse("LOCAL-12"),
            LocalNumber::new(12).map(LinkTarget::Local)
        );
    }

    #[test]
    fn github_key_is_lowercased() {
        let a = ExternalKey::parse("Example-Org/Repo.Name#12");
        let b = ExternalKey::parse("example-org/repo.name#12");
        assert_eq!(a, b);
        assert_eq!(
            a.map(|k| k.to_string()),
            Some("example-org/repo.name#12".into())
        );
    }

    #[test]
    fn github_key_rejects_bad_names() {
        for s in [
            "-org/repo#1",
            "org-/repo#1",
            "org/..#1",
            "org/#1",
            "/repo#1",
            "org/repo#0",
            "org/repo",
            "org/re po#1",
            "a/b/c#1",
            "org/repo#18446744073709551616",
        ] {
            assert_eq!(ExternalKey::parse(s), None, "{s}");
        }
    }

    #[test]
    fn github_name_lengths() {
        let owner39 = "o".repeat(39);
        let owner40 = "o".repeat(40);
        let repo100 = "r".repeat(100);
        let repo101 = "r".repeat(101);
        assert!(ExternalKey::parse(&format!("{owner39}/repo#1")).is_some());
        assert_eq!(ExternalKey::parse(&format!("{owner40}/repo#1")), None);
        assert!(ExternalKey::parse(&format!("example/{repo100}#1")).is_some());
        assert_eq!(ExternalKey::parse(&format!("example/{repo101}#1")), None);
    }

    #[test]
    fn github_owner_may_have_underscore() {
        assert_eq!(
            ExternalKey::parse("Jdoe_Example/tools#5").map(|k| k.to_string()),
            Some("jdoe_example/tools#5".into())
        );
    }

    #[test]
    fn link_target_tells_kinds_apart() {
        assert_eq!(
            LinkTarget::parse("LOCAL-3"),
            LocalNumber::new(3).map(LinkTarget::Local)
        );
        assert_eq!(
            LinkTarget::parse("t-abcd"),
            Some(LinkTarget::Roster("t-abcd".into()))
        );
        assert!(matches!(
            LinkTarget::parse("EXAMPLE-1"),
            Some(LinkTarget::External(ExternalKey::Jira { .. }))
        ));
        assert!(matches!(
            LinkTarget::parse("o/r#1"),
            Some(LinkTarget::External(ExternalKey::GitHub { .. }))
        ));
        assert_eq!(LinkTarget::parse("t-ABCD"), None);
        assert_eq!(LinkTarget::parse("gh-12"), None);
    }
}
