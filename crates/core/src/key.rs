//! ローカルの課題の番号と、結ぶ相手の Key の読み。
//!
//! - ローカルの課題の番号は `local-12` の形。読む時は大文字・小文字を問わず、出す時はいつも小文字にする
//!   （大文字の `LOCAL-12` は Jira の Key の形 `ABC-12` に当たり、roster が Jira へ回すため）。
//! - 外の課題の Key は、Jira の `ABC-12` と GitHub の `owner/repo#12`。GitHub の owner と repo は大文字・小文字を
//!   分けないので、小文字に寄せて持つ（`Org/Repo#1` と `org/repo#1` を同じ課題にする）。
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
        if !first.is_ascii_uppercase() || !rest_ok {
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

/// GitHub の owner の名（英数字と -。頭と終わりは - でない。39 字まで）。
fn github_owner(s: &str) -> bool {
    (1..=39).contains(&s.len())
        && !s.starts_with('-')
        && !s.ends_with('-')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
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
        ] {
            assert_eq!(LocalNumber::parse(s), None, "{s}");
        }
        assert_eq!(LocalNumber::new(0), None);
    }

    #[test]
    fn jira_key_is_uppercase_only() {
        assert_eq!(
            ExternalKey::parse("AI-119"),
            Some(ExternalKey::Jira {
                project: "AI".into(),
                number: 119
            })
        );
        assert_eq!(
            ExternalKey::parse("HEPTASCOPE-8").map(|k| k.to_string()),
            Some("HEPTASCOPE-8".into())
        );
        for s in ["ai-119", "A-1", "1A-2", "AI-0", "AI-", "AI-01"] {
            assert_eq!(ExternalKey::parse(s), None, "{s}");
        }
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
        ] {
            assert_eq!(ExternalKey::parse(s), None, "{s}");
        }
    }

    #[test]
    fn link_target_tells_kinds_apart() {
        assert_eq!(
            LinkTarget::parse("LOCAL-3"),
            LocalNumber::new(3).map(LinkTarget::Local)
        );
        assert_eq!(
            LinkTarget::parse("t-x7k2"),
            Some(LinkTarget::Roster("t-x7k2".into()))
        );
        assert!(matches!(
            LinkTarget::parse("AI-1"),
            Some(LinkTarget::External(ExternalKey::Jira { .. }))
        ));
        assert!(matches!(
            LinkTarget::parse("o/r#1"),
            Some(LinkTarget::External(ExternalKey::GitHub { .. }))
        ));
        assert_eq!(LinkTarget::parse("t-X7K2"), None);
        assert_eq!(LinkTarget::parse("gh-12"), None);
    }
}
