//! Pull requests through the installed `gh`. Merging is never forced: no `--admin`,
//! no `--delete-branch`. Tests give `gh` as a script through `gh_path`.

use std::path::Path;
use std::time::Duration;

use serde::Deserialize;

use super::{Opts, Output, READ, Tool, current_branch, exec, failure, patch, scrub};
use crate::error::{Error, Result};
use crate::model::{
    ChangeKind, ChangedFile, CheckState, FileDiff, Millis, PrCheck, PrState, PullRequest,
};
use crate::platform;

const GH_TIMEOUT: Duration = Duration::from_secs(120);
const PR_FIELDS: &str =
    "number,url,title,baseRefName,state,isDraft,createdAt,statusCheckRollup,files";

async fn gh(
    gh_path: Option<&Path>,
    dir: &Path,
    args: &[&str],
    stdin: Option<&[u8]>,
) -> Result<Output> {
    let program = platform::find_program("gh", gh_path)
        .await
        .map_err(|_| Error::Gh {
            message: "the GitHub CLI (gh) is not installed".into(),
        })?;
    let opts = Opts {
        stdin,
        timeout: GH_TIMEOUT,
        read_only: false,
        ..READ
    };
    let env = [
        ("GH_PROMPT_DISABLED", "1"),
        ("GH_NO_UPDATE_NOTIFIER", "1"),
        ("GH_SPINNER_DISABLED", "1"),
        ("NO_COLOR", "1"),
    ];
    let out = exec(Tool::Gh, &program, dir, args, opts, &env).await?;
    if out.success() {
        return Ok(out);
    }
    let text = String::from_utf8_lossy(&out.stderr).to_lowercase();
    Err(
        if text.contains("gh auth login") || text.contains("not logged in") {
            Error::Gh {
                message: "not logged in to GitHub: run `gh auth login`".into(),
            }
        } else if text.contains("none of the git remotes") || text.contains("no github remote") {
            Error::Gh {
                message: "this repository has no GitHub remote".into(),
            }
        } else {
            failure(Tool::Gh, &out, "gh")
        },
    )
}

// ------------------------------------------------------------------- parsing

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawPr {
    number: u32,
    url: String,
    title: String,
    base_ref_name: String,
    state: String,
    #[serde(default)]
    is_draft: bool,
    #[serde(default)]
    created_at: String,
    status_check_rollup: Option<Vec<RawCheck>>,
    files: Option<Vec<RawFile>>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct RawCheck {
    name: Option<String>,
    context: Option<String>,
    status: Option<String>,
    conclusion: Option<String>,
    state: Option<String>,
    started_at: Option<String>,
    completed_at: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawFile {
    path: String,
    #[serde(default)]
    additions: u32,
    #[serde(default)]
    deletions: u32,
    change_type: Option<String>,
}

/// An ISO 8601 time (`2024-05-06T07:08:09Z`, with an optional fraction and a `+HH:MM`
/// offset instead of the `Z`) to Unix milliseconds. Anything else is None. Days from civil
/// date: H. Hinnant's algorithm.
pub(crate) fn parse_time(text: &str) -> Option<Millis> {
    let bytes = text.as_bytes();
    let digit = |i: usize| bytes.get(i).filter(|b| b.is_ascii_digit()).is_some();
    let sep = |i: usize, c: &[u8]| bytes.get(i).is_some_and(|b| c.contains(b));
    let shape = [0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18]
        .into_iter()
        .all(digit)
        && sep(4, b"-")
        && sep(7, b"-")
        && sep(10, b"Tt ")
        && sep(13, b":")
        && sep(16, b":");
    if !shape {
        return None;
    }
    let num = |a: usize, b: usize| -> Option<i64> { text.get(a..b)?.parse().ok() };
    let (y, m, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (h, mi, s) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 60 {
        return None;
    }
    // Fraction of a second (ignored), then `Z` or an offset from UTC.
    let rest = text.get(19..)?;
    let rest = match rest.strip_prefix('.') {
        Some(fraction) => fraction.trim_start_matches(|c: char| c.is_ascii_digit()),
        None => rest,
    };
    let offset_minutes = match rest.as_bytes() {
        [] | [b'Z' | b'z'] => 0,
        [sign @ (b'+' | b'-'), tail @ ..] => {
            let tail = std::str::from_utf8(tail).ok()?;
            let (oh, om) = tail.split_once(':')?;
            let two_digits = |t: &str| t.len() == 2 && t.bytes().all(|b| b.is_ascii_digit());
            if !two_digits(oh) || !two_digits(om) {
                return None;
            }
            let minutes = oh.parse::<i64>().ok()? * 60 + om.parse::<i64>().ok()?;
            if minutes > 14 * 60 + 59 {
                return None;
            }
            if *sign == b'-' { -minutes } else { minutes }
        }
        _ => return None,
    };
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some((((days * 24 + h) * 60 + mi - offset_minutes) * 60 + s) * 1000)
}

fn check(raw: RawCheck) -> PrCheck {
    let state = match (
        raw.status.as_deref(),
        raw.conclusion.as_deref(),
        raw.state.as_deref(),
    ) {
        (Some(s), _, _) if s != "COMPLETED" => CheckState::Pending,
        (_, Some("SUCCESS" | "NEUTRAL"), _) | (_, _, Some("SUCCESS")) => CheckState::Passed,
        (_, Some("SKIPPED"), _) => CheckState::Skipped,
        (_, _, Some("PENDING" | "EXPECTED")) => CheckState::Pending,
        _ => CheckState::Failed,
    };
    let seconds = match (&raw.started_at, &raw.completed_at) {
        (Some(a), Some(b)) if state != CheckState::Pending => parse_time(a)
            .zip(parse_time(b))
            .and_then(|(a, b)| u32::try_from((b - a) / 1000).ok()),
        _ => None,
    };
    PrCheck {
        name: raw.name.or(raw.context).unwrap_or_default(),
        state,
        seconds,
    }
}

fn pull_request(raw: RawPr) -> PullRequest {
    let state = match raw.state.as_str() {
        "MERGED" => PrState::Merged,
        "CLOSED" => PrState::Closed,
        _ if raw.is_draft => PrState::Draft,
        _ => PrState::Open,
    };
    let files = raw
        .files
        .unwrap_or_default()
        .into_iter()
        .map(|f| ChangedFile {
            change: match f.change_type.as_deref() {
                Some("ADDED") => ChangeKind::Added,
                Some("DELETED") => ChangeKind::Deleted,
                Some("RENAMED") => ChangeKind::Renamed,
                _ => ChangeKind::Modified,
            },
            path: f.path,
            added: f.additions,
            removed: f.deletions,
        });
    PullRequest {
        number: raw.number,
        url: raw.url,
        title: raw.title,
        base: raw.base_ref_name,
        state,
        checks: raw
            .status_check_rollup
            .unwrap_or_default()
            .into_iter()
            .map(check)
            .collect(),
        files: files.collect(),
        reviewed_by: None,
        review_summary: None,
        opened_at: parse_time(&raw.created_at).unwrap_or(0),
    }
}

// ----------------------------------------------------------------- operations

pub async fn view_pr(gh_path: Option<&Path>, dir: &Path, number: u32) -> Result<PullRequest> {
    let number = number.to_string();
    let out = gh(
        gh_path,
        dir,
        &["pr", "view", &number, "--json", PR_FIELDS],
        None,
    )
    .await?;
    Ok(pull_request(serde_json::from_slice(&out.stdout)?))
}

/// The commit the PR's branch pointed at on GitHub. Lets `remove` prove that nothing
/// local is lost even when the remote branch was deleted and pruned.
pub async fn pr_head_sha(gh_path: Option<&Path>, dir: &Path, number: u32) -> Result<String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Head {
        head_ref_oid: String,
    }
    let number = number.to_string();
    let out = gh(
        gh_path,
        dir,
        &["pr", "view", &number, "--json", "headRefOid"],
        None,
    )
    .await?;
    Ok(serde_json::from_slice::<Head>(&out.stdout)?.head_ref_oid)
}

/// Opens a PR for the branch checked out in `worktree`, or returns the one already
/// open for it. Title and body travel by flag and stdin, never through a shell.
pub async fn create_pr(
    gh_path: Option<&Path>,
    worktree: &Path,
    title: &str,
    body: &str,
    base: &str,
    draft: bool,
) -> Result<PullRequest> {
    let branch = current_branch(worktree).await?;
    let list = gh(
        gh_path,
        worktree,
        &[
            "pr", "list", "--head", &branch, "--state", "open", "--json", "number", "--limit", "1",
        ],
        None,
    )
    .await?;
    #[derive(Deserialize)]
    struct Number {
        number: u32,
    }
    let open: Vec<Number> = serde_json::from_slice(&list.stdout)?;
    if let Some(first) = open.first() {
        return view_pr(gh_path, worktree, first.number).await;
    }
    let mut args = vec![
        "pr",
        "create",
        "--title",
        title,
        "--body-file",
        "-",
        "--base",
        base,
        "--head",
        &branch,
    ];
    if draft {
        args.push("--draft");
    }
    let out = gh(gh_path, worktree, &args, Some(body.as_bytes())).await?;
    let text = String::from_utf8_lossy(&out.stdout);
    let number = text
        .lines()
        .rev()
        .find_map(|l| l.trim().rsplit('/').next()?.parse::<u32>().ok())
        .ok_or_else(|| Error::Gh {
            message: format!("gh did not print the PR address: {}", scrub(&text)),
        })?;
    view_pr(gh_path, worktree, number).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RepoMerge {
    squash_merge_allowed: bool,
    merge_commit_allowed: bool,
    rebase_merge_allowed: bool,
    viewer_default_merge_method: Option<String>,
}

/// The viewer's default method when the repository allows it, else the first allowed.
fn merge_flag(repo: &RepoMerge) -> Option<&'static str> {
    let allowed = |flag: &str| match flag {
        "--squash" => repo.squash_merge_allowed,
        "--merge" => repo.merge_commit_allowed,
        _ => repo.rebase_merge_allowed,
    };
    let preferred = match repo.viewer_default_merge_method.as_deref() {
        Some("SQUASH") => Some("--squash"),
        Some("MERGE") => Some("--merge"),
        Some("REBASE") => Some("--rebase"),
        _ => None,
    };
    preferred
        .into_iter()
        .chain(["--squash", "--merge", "--rebase"])
        .find(|f| allowed(f))
}

/// Merges the PR with the method the repository allows. Checks and reviews are not
/// bypassed. The caller reads the PR again afterwards.
pub async fn merge_pr(gh_path: Option<&Path>, dir: &Path, number: u32) -> Result<()> {
    let out = gh(
        gh_path,
        dir,
        &[
            "repo",
            "view",
            "--json",
            "squashMergeAllowed,mergeCommitAllowed,rebaseMergeAllowed,viewerDefaultMergeMethod",
        ],
        None,
    )
    .await?;
    let repo: RepoMerge = serde_json::from_slice(&out.stdout)?;
    let flag = merge_flag(&repo).ok_or_else(|| Error::Gh {
        message: "the repository allows no merge method".into(),
    })?;
    let number = number.to_string();
    gh(gh_path, dir, &["pr", "merge", &number, flag], None).await?;
    Ok(())
}

/// One file of the PR, from local git: the branch in `dir` against its merge base
/// with `base`. Works offline, from what was last fetched.
pub async fn pr_file_diff(dir: &Path, base: &str, path: &str) -> Result<FileDiff> {
    let valid = super::git_try(dir, &["check-ref-format", &format!("refs/heads/{base}")]).await?;
    if !valid.success() {
        return Err(Error::Invalid(format!("bad base branch {base}")));
    }
    let remote = format!("refs/remotes/origin/{base}");
    let local = format!("refs/heads/{base}");
    for candidate in [remote, local] {
        if super::git_try(dir, &["show-ref", "--verify", "--quiet", &candidate])
            .await?
            .success()
        {
            return patch(dir, &[&format!("{candidate}...HEAD")], path).await;
        }
    }
    Err(Error::Git {
        message: format!("base branch {base} is not here; fetch it first"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_parses() {
        assert_eq!(parse_time("1970-01-02T00:00:01Z"), Some(86_401_000));
        assert_eq!(parse_time("2024-03-01T00:00:00Z"), Some(1_709_251_200_000));
        assert_eq!(parse_time("nope"), None);
        // What Claude prints: fraction and offset.
        assert_eq!(
            parse_time("2026-12-21T20:40:00+00:00"),
            parse_time("2026-12-21T20:40:00Z")
        );
        assert_eq!(
            parse_time("2026-12-21T20:40:00.123456Z"),
            parse_time("2026-12-21T20:40:00Z")
        );
        assert_eq!(
            parse_time("2026-12-21T17:40:00-03:00"),
            parse_time("2026-12-21T20:40:00Z")
        );
        for odd in [
            "2026-13-21T20:40:00Z",
            "2026-12-21T25:40:00Z",
            "2026-12-21T20:40:00+3",
            "2026-12-21T20:40:00 junk",
            "2026-+1-21T20:40:00Z",
            "２０２６-12-21T20:40:00Z",
            "",
        ] {
            assert_eq!(parse_time(odd), None, "{odd}");
        }
    }

    fn repo(s: bool, m: bool, r: bool, d: &str) -> RepoMerge {
        RepoMerge {
            squash_merge_allowed: s,
            merge_commit_allowed: m,
            rebase_merge_allowed: r,
            viewer_default_merge_method: Some(d.into()),
        }
    }

    #[test]
    fn merge_method_follows_the_viewer_default() {
        assert_eq!(
            merge_flag(&repo(true, true, true, "REBASE")),
            Some("--rebase")
        );
        assert_eq!(
            merge_flag(&repo(true, true, false, "REBASE")),
            Some("--squash")
        );
        assert_eq!(
            merge_flag(&repo(false, true, false, "SQUASH")),
            Some("--merge")
        );
        assert_eq!(merge_flag(&repo(false, false, false, "SQUASH")), None);
    }

    #[test]
    fn check_states() {
        let run = |status: &str, conclusion: Option<&str>| {
            check(RawCheck {
                name: Some("ci".into()),
                status: Some(status.into()),
                conclusion: conclusion.map(Into::into),
                started_at: Some("2024-01-01T00:00:00Z".into()),
                completed_at: Some("2024-01-01T00:01:30Z".into()),
                ..RawCheck::default()
            })
        };
        assert_eq!(run("IN_PROGRESS", None).state, CheckState::Pending);
        assert_eq!(run("COMPLETED", Some("SUCCESS")).seconds, Some(90));
        assert_eq!(run("COMPLETED", Some("SKIPPED")).state, CheckState::Skipped);
        assert_eq!(
            run("COMPLETED", Some("CANCELLED")).state,
            CheckState::Failed
        );
    }
}
