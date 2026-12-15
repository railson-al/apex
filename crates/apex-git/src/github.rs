//! Detalhes e revisão de PRs via CLI autenticada, sem abrir navegador ou shell.

use crate::{run, validate_ref, GitError, Result, MAX_READ_BYTES};
use apex_protocol::{PrCheck, PrDetail, PrReview, PrReviewEvent};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Github {
    program: PathBuf,
}

impl Default for Github {
    fn default() -> Self {
        Self::new("gh")
    }
}

impl Github {
    /// Executável da CLI (também permite wrappers locais e fixtures de integração).
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
        }
    }

    fn run(&self, repo: &Path, args: &[&str]) -> Result<String> {
        let program = self
            .program
            .to_str()
            .ok_or_else(|| GitError::Parse("caminho da CLI inválido".into()))?;
        let text = run(program, repo, args)?;
        if text.len() > MAX_READ_BYTES as usize {
            return Err(GitError::TooLarge(text.len() as u64));
        }
        Ok(text)
    }

    pub fn snapshot(&self, repo: &Path, selector: &str) -> Result<PrDetail> {
        validate_ref(selector)?;
        let raw = self.run(repo, &["pr", "view", selector, "--json", FIELDS])?;
        parse_detail(&raw)
    }

    pub fn detail(&self, repo: &Path, selector: &str) -> Result<PrDetail> {
        let mut detail = self.snapshot(repo, selector)?;
        // Usa o número retornado pelo GitHub para não resolver a branch novamente.
        detail.diff = self.run(
            repo,
            &["pr", "diff", &detail.number.to_string(), "--color=never"],
        )?;
        Ok(detail)
    }

    pub fn find(&self, repo: &Path, head: &str, base: &str) -> Result<Option<PrDetail>> {
        validate_ref(head)?;
        validate_ref(base)?;
        let raw = self.run(
            repo,
            &[
                "pr", "list", "--head", head, "--base", base, "--state", "all", "--limit", "100",
                "--json", FIELDS,
            ],
        )?;
        let rows: Vec<serde_json::Value> =
            serde_json::from_str(&raw).map_err(|e| GitError::Parse(e.to_string()))?;
        let mut matches = Vec::new();
        for row in rows {
            let p = parse_detail(&row.to_string())?;
            if p.head_ref == head && p.base_ref == base {
                matches.push(p);
            }
        }
        let mut open = matches.iter().filter(|p| p.state == "OPEN");
        let first = open.next().cloned();
        if open.next().is_some() {
            return Err(GitError::Parse(
                "mais de um PR aberto para a branch da task".into(),
            ));
        }
        Ok(first.or_else(|| matches.into_iter().next()))
    }

    pub fn create(
        &self,
        repo: &Path,
        head: &str,
        base: &str,
        title: &str,
        body: &str,
    ) -> Result<PrDetail> {
        use std::io::Write;
        use std::process::{Command, Stdio};
        validate_ref(head)?;
        validate_ref(base)?;
        let mut child = Command::new(&self.program)
            .current_dir(repo)
            .env("GH_PROMPT_DISABLED", "1")
            .args([
                "pr",
                "create",
                "--head",
                head,
                "--base",
                base,
                "--title",
                title,
                "--body-file",
                "-",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| GitError::Spawn("gh".into(), e))?;
        let written = child
            .stdin
            .take()
            .expect("stdin da CLI")
            .write_all(body.as_bytes());
        let out = child.wait_with_output().map_err(GitError::Io)?;
        if !out.status.success() {
            return Err(GitError::Command {
                cmd: "gh pr create".into(),
                stderr: String::from_utf8_lossy(&out.stderr).trim().into(),
            });
        }
        written.map_err(GitError::Io)?;
        let url = String::from_utf8_lossy(&out.stdout).trim().to_string();
        self.snapshot(repo, &url)
    }

    pub fn review(&self, repo: &Path, number: u64, event: PrReviewEvent, body: &str) -> Result<()> {
        if number == 0 {
            return Err(GitError::Parse("número do PR inválido".into()));
        }
        if event == PrReviewEvent::RequestChanges && body.trim().is_empty() {
            return Err(GitError::Parse("descreva as alterações solicitadas".into()));
        }
        let flag = match event {
            PrReviewEvent::Approve => "--approve",
            PrReviewEvent::RequestChanges => "--request-changes",
        };
        self.run(
            repo,
            &["pr", "review", &number.to_string(), flag, "--body", body],
        )
        .map(|_| ())
    }
}

const FIELDS: &str = "number,title,state,author,headRefName,headRefOid,baseRefName,url,isDraft,body,mergeable,reviewDecision,statusCheckRollup,reviews";

pub fn parse_detail(raw: &str) -> Result<PrDetail> {
    let v: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| GitError::Parse(e.to_string()))?;
    let string = |key: &str| v[key].as_str().unwrap_or_default().to_string();
    let number = v["number"]
        .as_u64()
        .filter(|n| *n > 0)
        .ok_or_else(|| GitError::Parse("PR sem número".into()))?;
    if !v.is_object() || string("url").is_empty() || string("headRefName").is_empty() {
        return Err(GitError::Parse("detalhes do PR incompletos".into()));
    }
    let checks = v["statusCheckRollup"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| PrCheck {
            name: c["name"]
                .as_str()
                .or(c["context"].as_str())
                .unwrap_or("Check")
                .into(),
            status: c["status"]
                .as_str()
                .or(c["state"].as_str())
                .unwrap_or_default()
                .into(),
            conclusion: c["conclusion"]
                .as_str()
                .or(c["state"].as_str())
                .unwrap_or_default()
                .into(),
            url: c["detailsUrl"]
                .as_str()
                .or(c["targetUrl"].as_str())
                .unwrap_or_default()
                .into(),
        })
        .collect();
    Ok(PrDetail {
        head_oid: string("headRefOid"),
        reviews: v["reviews"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| PrReview {
                id: r["id"].as_str().unwrap_or_default().into(),
                author: r["author"]["login"].as_str().unwrap_or_default().into(),
                state: r["state"].as_str().unwrap_or_default().into(),
                body: r["body"].as_str().unwrap_or_default().into(),
            })
            .collect(),
        number,
        title: string("title"),
        state: string("state"),
        author: v["author"]["login"].as_str().unwrap_or_default().into(),
        head_ref: string("headRefName"),
        base_ref: string("baseRefName"),
        url: string("url"),
        is_draft: v["isDraft"].as_bool().unwrap_or(false),
        body: string("body"),
        mergeable: string("mergeable"),
        review_decision: string("reviewDecision"),
        checks,
        diff: String::new(),
    })
}
