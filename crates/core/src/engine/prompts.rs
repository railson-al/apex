//! What the engine says to the agents, and how it reads what they answer.
//!
//! Prompts are English; the agent is told to answer in the language of the task. A stage
//! that must hand structured data to the next one ends its last message with one fenced
//! `json` block. The parser tolerates text around the block and is strict about the types
//! inside it and about sizes.

use serde::Deserialize;

use crate::model::{AgentStage, Item, ItemBody, Plan, ReviewReport, ReviewVerdict};

const MAX_BLOCK: usize = 256 * 1024;
const MAX_LIST: usize = 200;
const MAX_TEXT: usize = 20_000;
/// Manual checks are one-line items for a checklist: few and short, or nobody reads them.
const MAX_CHECKS: usize = 20;
const MAX_CHECK_CHARS: usize = 400;
const TITLE_CHARS: usize = 48;
const TRANSCRIPT_CHARS: usize = 16_000;

/// The first line of the first message, cut at a character boundary.
pub(crate) fn title_from(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let mut title: String = line.chars().take(TITLE_CHARS).collect();
    if line.chars().count() > TITLE_CHARS {
        title.push('…');
    }
    title
}

pub(crate) fn stage_name(stage: AgentStage) -> &'static str {
    match stage {
        AgentStage::Searching => "searching",
        AgentStage::Planning => "planning",
        AgentStage::Implementation => "implementation",
        AgentStage::Review => "review",
    }
}

/// Everything a stage prompt is made from.
pub(crate) struct StageInput<'a> {
    pub title: &'a str,
    pub description: &'a str,
    pub research: Option<&'a str>,
    pub plan: Option<&'a str>,
    pub implementation: Option<&'a str>,
    pub review: Option<&'a str>,
    /// This stage's own earlier result, when it runs again.
    pub previous: Option<&'a str>,
    /// What the user or the review asked for.
    pub feedback: Option<&'a str>,
    pub round: u32,
    /// Review only: the commit the branch started from.
    pub merge_base: Option<&'a str>,
}

const PLAN_SHAPE: &str = r#"```json
{"steps": ["first step", "second step"], "files": ["path/of/a/file/to/change"], "tests": ["a test to write or run"]}
```"#;
const IMPLEMENTATION_SHAPE: &str = r#"```json
{"summary": "what you did", "commitMessage": "feat(scope): a Conventional Commit message", "tests": ["what you ran and the result"]}
```"#;
const REVIEW_SHAPE: &str = r#"```json
{"approved": true, "problems": [], "manual_checks": [], "summary": "your verdict in a few lines"}
```"#;

/// What a review may and may not hold against the change. The sandbox the review runs in is
/// not the user's machine, so what only the user can check goes to the user, not back to
/// Implementation, which would loop for ever.
const REVIEW_SCOPE: &str = "Judge the code, and the tests that can run in this environment. \
Anything that needs the user's credentials or accounts, a real external service, a running full \
environment, a browser, or network access that this environment blocks is NOT a reason to reject \
the change: it cannot be checked from here, and sending the change back would not fix it. List \
each such check in \"manual_checks\", one short line saying what the user should do, and approve \
if the code is right. Reject only for real problems in the change: bugs, missing or wrong code, \
tests that could have been written and run here but were not, tests that can run here and fail, \
or a plan that was not followed. Put each of those in \"problems\". The user does the manual \
checks by hand: they are never sent back to the agent that writes the code.";

/// Said to Implementation when it has a review to answer.
const REVIEW_FEEDBACK_SCOPE: &str = "Answer the problems of the review, and only those. Do not try \
to check what needs the user's credentials, accounts, real external services or a full \
environment: the user does that by hand.";

pub(crate) fn stage_prompt(stage: AgentStage, input: &StageInput<'_>) -> String {
    let mut out = String::new();
    out.push_str(
        "You are one step of an automated coding workflow. Answer in the language of the \
         task (the language of its title and description).\n\n",
    );
    out.push_str(&format!(
        "Stage: {}\nRound: {}\n\n## Task\nTitle: {}\n",
        stage_name(stage),
        input.round,
        input.title
    ));
    if !input.description.trim().is_empty() {
        out.push_str(&format!("\n{}\n", input.description.trim()));
    }
    let mut section = |name: &str, text: Option<&str>| {
        if let Some(t) = text.filter(|t| !t.trim().is_empty()) {
            out.push_str(&format!("\n## {name}\n{}\n", t.trim()));
        }
    };
    section("Research", input.research);
    section("Plan", input.plan);
    section("Implementation", input.implementation);
    section("Latest review", input.review);
    section("Your previous result for this stage", input.previous);
    section("Feedback to address", input.feedback);
    out.push_str("\n## What to do\n");
    match stage {
        AgentStage::Searching => out.push_str(
            "Read the project, and the web if it helps, to understand what the task needs. \
             Do not change any file. Finish with a short summary of what you found, with the \
             relevant files and links.\n",
        ),
        AgentStage::Planning => out.push_str(&format!(
            "Read only; do not change any file. Write a plan for the task. End your last \
             message with exactly one fenced json block of this shape, and nothing after it:\n\
             {PLAN_SHAPE}\n"
        )),
        AgentStage::Implementation => {
            out.push_str(&format!(
                "Carry out the plan in the working directory: edit files and run commands, and \
                 run the tests that apply. Do not commit and do not push: the application \
                 commits for you. End your last message with exactly one fenced json block of \
                 this shape, and nothing after it:\n{IMPLEMENTATION_SHAPE}\n"
            ));
            if input.review.is_some() {
                out.push_str(&format!("\n{REVIEW_FEEDBACK_SCOPE}\n"));
            }
        }
        AgentStage::Review => {
            let base = input.merge_base.unwrap_or("the default branch");
            out.push_str(&format!(
                "Review the change made for this task. See it with `git diff {base}..HEAD` \
                 (and `git log {base}..HEAD`). Ignore uncommitted files. You may run the \
                 tests, but do not change any file. Approve only if the change does what the \
                 task asks and is correct.\n\n{REVIEW_SCOPE}\n\nEnd your last message with \
                 exactly one fenced json block of this shape, and nothing after it:\n\
                 {REVIEW_SHAPE}\n"
            ));
        }
    }
    out
}

/// A message to the session of a stage that is going on, with the user's text.
pub(crate) fn continue_prompt(stage: AgentStage, text: &str) -> String {
    let shape = match stage {
        AgentStage::Searching => "Reply with the updated summary.".to_owned(),
        AgentStage::Planning => format!(
            "Reply with the updated plan, ending your last message with the same json block:\n{PLAN_SHAPE}"
        ),
        AgentStage::Implementation => format!(
            "Do what is asked, then end your last message with the same json block:\n{IMPLEMENTATION_SHAPE}"
        ),
        AgentStage::Review => {
            format!("End your last message with the same json block:\n{REVIEW_SHAPE}")
        }
    };
    format!(
        "Stage: {}\n\n{}\n\n{shape}\n",
        stage_name(stage),
        text.trim()
    )
}

pub(crate) fn retry_prompt(stage: AgentStage, reason: &str) -> String {
    continue_prompt(
        stage,
        &format!(
            "Your last message could not be used: {reason}. Send the final result again, \
             in the format the stage requires."
        ),
    )
}

pub(crate) const CONTINUE_CHAT: &str =
    "The previous message was cut off. Continue where you stopped.";

pub(crate) fn permission_answer_prompt(allowed: bool, what: &str) -> String {
    if allowed {
        format!("The user approved this action: {what}. Continue with your work.")
    } else {
        format!(
            "The user denied this action: {what}. Do not do it; continue with your work in \
             another way or explain what is blocked."
        )
    }
}

/// Several requests allowed at once, for a session that has to start again.
pub(crate) fn permissions_allowed_prompt(what: &[String]) -> String {
    match what {
        [one] => permission_answer_prompt(true, one),
        many => {
            let list: Vec<String> = many.iter().map(|w| format!("- {w}")).collect();
            format!(
                "The user approved these actions:\n{}\nContinue with your work.",
                list.join("\n")
            )
        }
    }
}

/// Context for a session that cannot resume the old one: the conversation as plain text,
/// the newest part when it is long.
pub(crate) fn with_transcript(items: &[Item], text: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    for item in items {
        match &item.body {
            ItemBody::User { text } => lines.push(format!("User: {}", text.trim())),
            ItemBody::Agent { text } if !text.trim().is_empty() => {
                lines.push(format!("Agent: {}", text.trim()));
            }
            _ => {}
        }
    }
    let mut kept: Vec<&str> = Vec::new();
    let mut size = 0usize;
    for line in lines.iter().rev() {
        size += line.chars().count();
        if size > TRANSCRIPT_CHARS && !kept.is_empty() {
            break;
        }
        kept.push(line);
    }
    kept.reverse();
    if kept.is_empty() {
        return text.to_owned();
    }
    format!(
        "This conversation was held with another model or account. Use it only as context; \
         do not repeat it.\n\n<conversation>\n{}\n</conversation>\n\nNew message from the \
         user:\n{text}",
        kept.join("\n\n")
    )
}

pub(crate) fn plan_text(plan: &Plan) -> String {
    let list = |name: &str, items: &[String]| {
        if items.is_empty() {
            String::new()
        } else {
            format!(
                "{name}:\n{}\n",
                items
                    .iter()
                    .map(|i| format!("- {i}"))
                    .collect::<Vec<_>>()
                    .join("\n")
            )
        }
    };
    format!(
        "{}{}{}",
        list("Steps", &plan.steps),
        list("Files", &plan.files),
        list("Tests", &plan.tests)
    )
}

/// The text of a pull request. `report` is the last review: when the user approved the task
/// although it was not approved, the review's points are listed as still open, and whatever
/// the review could not verify is a checklist for whoever merges.
pub(crate) fn pr_body(
    plan: Option<&Plan>,
    summary: &str,
    review: &str,
    report: Option<&ReviewReport>,
) -> String {
    let mut out = String::new();
    if let Some(plan) = plan {
        out.push_str("## Plan\n\n");
        out.push_str(&plan_text(plan));
        out.push('\n');
    }
    if !summary.trim().is_empty() {
        out.push_str("## Summary\n\n");
        out.push_str(summary.trim());
        out.push_str("\n\n");
    }
    match report {
        Some(r) if r.verdict == ReviewVerdict::ApprovedAnyway => {
            out.push_str("## Review not approved: open points\n\n");
            out.push_str(
                "The automated review did not approve this change. It was approved anyway by \
                 the user, so these points may still be open.\n\n",
            );
            if !r.summary.trim().is_empty() {
                out.push_str(r.summary.trim());
                out.push_str("\n\n");
            }
            for problem in &r.problems {
                out.push_str(&format!("- {}\n", problem.trim()));
            }
            if !r.problems.is_empty() {
                out.push('\n');
            }
        }
        _ if !review.trim().is_empty() => {
            out.push_str("## Review\n\n");
            out.push_str(review.trim());
            out.push_str("\n\n");
        }
        _ => {}
    }
    if let Some(r) = report.filter(|r| !r.manual_checks.is_empty()) {
        out.push_str("## To verify manually\n\n");
        out.push_str("The review could not check these from its environment:\n\n");
        for check in &r.manual_checks {
            out.push_str(&format!("- [ ] {check}\n"));
        }
    }
    out.truncate(out.trim_end().len());
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

// ------------------------------------------------------------------ parsing

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Parsed {
    Research(String),
    Plan(Plan),
    Implementation {
        summary: String,
        commit_message: String,
        tests: Vec<String>,
    },
    Review {
        approved: bool,
        problems: Vec<String>,
        manual_checks: Vec<String>,
        summary: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Output {
    pub parsed: Parsed,
    /// The agent's text without its trailing json block.
    pub clean: String,
}

#[derive(Deserialize)]
struct PlanOut {
    steps: Vec<String>,
    #[serde(default)]
    files: Vec<String>,
    #[serde(default)]
    tests: Vec<String>,
}

#[derive(Deserialize)]
struct ImplementationOut {
    summary: String,
    #[serde(rename = "commitMessage")]
    commit_message: String,
    #[serde(default)]
    tests: Vec<String>,
}

#[derive(Deserialize)]
struct ReviewOut {
    approved: bool,
    #[serde(default)]
    problems: Vec<String>,
    /// Older outputs, and agents that have nothing to list, leave it out.
    #[serde(default, alias = "manualChecks")]
    manual_checks: Vec<String>,
    #[serde(default)]
    summary: String,
}

/// Manual checks come from an agent and end up in a checklist in a pull request: each is one
/// line of plain text (no control characters, so it cannot start a new list item or heading),
/// empty and repeated ones go, and the list and each line are cut to a size a person reads.
fn clean_checks(raw: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in raw {
        let line: String = item
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if line.is_empty() {
            continue;
        }
        let line = if line.chars().count() > MAX_CHECK_CHARS {
            let mut cut: String = line.chars().take(MAX_CHECK_CHARS).collect();
            cut.push('…');
            cut
        } else {
            line
        };
        if !out.contains(&line) {
            out.push(line);
        }
        if out.len() == MAX_CHECKS {
            break;
        }
    }
    out
}

/// The last fenced `json` block: its content and the byte range it covers with the fences.
fn json_block(text: &str) -> Option<(&str, usize, usize)> {
    let start = text.rfind("```json")?;
    let body_start = start + "```json".len();
    let rest = text.get(body_start..)?;
    let close = rest.find("```")?;
    let body = rest.get(..close)?;
    Some((body, start, body_start + close + 3))
}

fn bounded(lists: &[&[String]], texts: &[&str]) -> Result<(), String> {
    if lists.iter().any(|l| l.len() > MAX_LIST) {
        return Err("a list in the json block is too long".into());
    }
    let too_long = |s: &str| s.chars().count() > MAX_TEXT;
    if lists.iter().flat_map(|l| l.iter()).any(|s| too_long(s)) || texts.iter().any(|s| too_long(s))
    {
        return Err("a text in the json block is too long".into());
    }
    Ok(())
}

pub(crate) fn parse(stage: AgentStage, text: &str) -> Result<Output, String> {
    if stage == AgentStage::Searching {
        let research = text.trim();
        if research.is_empty() {
            return Err("the message has no text".into());
        }
        return Ok(Output {
            parsed: Parsed::Research(research.to_owned()),
            clean: text.to_owned(),
        });
    }
    let (body, start, end) =
        json_block(text).ok_or_else(|| "the message does not end with a json block".to_owned())?;
    if body.len() > MAX_BLOCK {
        return Err("the json block is too large".into());
    }
    let bad =
        |e: serde_json::Error| format!("the json block does not have the required shape ({e})");
    let parsed = match stage {
        AgentStage::Searching => return Err("unreachable".into()),
        AgentStage::Planning => {
            let p: PlanOut = serde_json::from_str(body).map_err(bad)?;
            if p.steps.is_empty() {
                return Err("the plan has no steps".into());
            }
            bounded(&[&p.steps, &p.files, &p.tests], &[])?;
            Parsed::Plan(Plan {
                steps: p.steps,
                files: p.files,
                tests: p.tests,
            })
        }
        AgentStage::Implementation => {
            let p: ImplementationOut = serde_json::from_str(body).map_err(bad)?;
            if p.commit_message.trim().is_empty() {
                return Err("commitMessage is empty".into());
            }
            bounded(&[&p.tests], &[&p.summary, &p.commit_message])?;
            Parsed::Implementation {
                summary: p.summary,
                commit_message: p.commit_message,
                tests: p.tests,
            }
        }
        AgentStage::Review => {
            let p: ReviewOut = serde_json::from_str(body).map_err(bad)?;
            bounded(&[&p.problems], &[&p.summary])?;
            Parsed::Review {
                approved: p.approved,
                problems: p.problems,
                manual_checks: clean_checks(p.manual_checks),
                summary: p.summary,
            }
        }
    };
    let before = text.get(..start).unwrap_or("").trim_end();
    let after = text.get(end..).unwrap_or("").trim();
    let clean = match (before.is_empty(), after.is_empty()) {
        (_, true) => before.to_owned(),
        (true, false) => after.to_owned(),
        (false, false) => format!("{before}\n\n{after}"),
    };
    Ok(Output { parsed, clean })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_cut_at_a_char_boundary() {
        assert_eq!(title_from("\n  hello world \nsecond"), "hello world");
        let long = "é".repeat(60);
        let title = title_from(&long);
        assert_eq!(title.chars().count(), TITLE_CHARS + 1);
        assert!(title.ends_with('…'));
    }

    #[test]
    fn plan_is_found_among_text_and_the_block_is_stripped() {
        let text =
            "Here is the plan.\n```json\n{\"steps\":[\"a\"],\"files\":[\"f\"],\"tests\":[]}\n```\n";
        let out = parse(AgentStage::Planning, text).unwrap();
        assert_eq!(out.clean, "Here is the plan.");
        assert_eq!(
            out.parsed,
            Parsed::Plan(Plan {
                steps: vec!["a".into()],
                files: vec!["f".into()],
                tests: vec![],
            })
        );
    }

    #[test]
    fn the_last_block_wins_and_types_are_strict() {
        let text = "```json\n{\"approved\":false}\n```\nlater\n```json\n{\"approved\":true,\"problems\":[],\"summary\":\"ok\"}\n```";
        let out = parse(AgentStage::Review, text).unwrap();
        assert!(matches!(out.parsed, Parsed::Review { approved: true, .. }));
        let bad = "```json\n{\"approved\":\"yes\"}\n```";
        assert!(parse(AgentStage::Review, bad).is_err());
        assert!(parse(AgentStage::Review, "no block").is_err());
        assert!(parse(AgentStage::Planning, "```json\n{\"steps\":[]}\n```").is_err());
        assert!(
            parse(
                AgentStage::Implementation,
                "```json\n{\"summary\":\"s\",\"commitMessage\":\" \"}\n```"
            )
            .is_err()
        );
    }

    #[test]
    fn sizes_are_bounded() {
        let steps = vec!["x"; MAX_LIST + 1].join("\",\"");
        let text = format!("```json\n{{\"steps\":[\"{steps}\"]}}\n```");
        assert!(parse(AgentStage::Planning, &text).is_err());
    }

    #[test]
    fn the_transcript_keeps_the_newest_part() {
        let item = |n: i64, body| Item {
            id: crate::model::ItemId::generate(),
            thread_id: crate::model::ThreadId::generate(),
            seq: n,
            created_at: 0,
            body,
        };
        let items = vec![
            item(
                1,
                ItemBody::User {
                    text: "a".repeat(TRANSCRIPT_CHARS),
                },
            ),
            item(
                2,
                ItemBody::Agent {
                    text: "recent answer".into(),
                },
            ),
        ];
        let text = with_transcript(&items, "next");
        assert!(text.contains("recent answer") && text.ends_with("next"));
        assert!(!text.contains(&"a".repeat(100)));
    }

    fn input<'a>() -> StageInput<'a> {
        StageInput {
            title: "t",
            description: "",
            research: None,
            plan: None,
            implementation: None,
            review: None,
            previous: None,
            feedback: None,
            round: 1,
            merge_base: Some("abc"),
        }
    }

    fn review_json(extra: &str) -> String {
        format!("```json\n{{\"approved\":true,\"problems\":[],\"summary\":\"ok\"{extra}}}\n```")
    }

    fn manual_checks_of(text: &str) -> Vec<String> {
        match parse(AgentStage::Review, text).unwrap().parsed {
            Parsed::Review { manual_checks, .. } => manual_checks,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_review_prompt_keeps_what_only_the_user_can_check_out_of_the_verdict() {
        let prompt = stage_prompt(AgentStage::Review, &input());
        // What cannot be verified here is not a reason to reject, it goes to the user...
        for needle in [
            "NOT a reason to reject",
            "credentials",
            "real external service",
            "running full environment",
            "browser",
            "network access",
            "manual_checks",
            "approve if the code is right",
        ] {
            assert!(prompt.contains(needle), "{needle}: {prompt}");
        }
        // ...and a real problem still is one.
        for needle in [
            "bugs",
            "tests that could have been written and run here",
            "tests that can run here and fail",
            "plan that was not followed",
        ] {
            assert!(prompt.contains(needle), "{needle}: {prompt}");
        }
        // The rest of the prompt is as it was, and the answer shape lists the new field.
        assert!(prompt.contains("git diff abc..HEAD"));
        assert!(prompt.contains("do not change any file"));
        assert!(prompt.contains("\"manual_checks\": []"));
        assert!(continue_prompt(AgentStage::Review, "x").contains("manual_checks"));
        // No other stage hears about it.
        assert!(!stage_prompt(AgentStage::Planning, &input()).contains("manual_checks"));
    }

    #[test]
    fn implementation_is_not_asked_to_do_the_manual_checks() {
        let plain = stage_prompt(AgentStage::Implementation, &input());
        assert!(!plain.contains("by hand"));
        let with_review = StageInput {
            review: Some("Not approved.\nProblems:\n- add a newline"),
            ..input()
        };
        let prompt = stage_prompt(AgentStage::Implementation, &with_review);
        assert!(prompt.contains("add a newline"));
        assert!(prompt.contains("Do not try to check what needs the user's credentials"));
        assert!(prompt.contains("the user does that by hand"));
    }

    #[test]
    fn manual_checks_are_optional_and_old_outputs_still_parse() {
        assert!(manual_checks_of(&review_json("")).is_empty());
        let checks = manual_checks_of(&review_json(r#","manual_checks":["run the real one"]"#));
        assert_eq!(checks, ["run the real one"]);
        // The camelCase spelling the other fields use is understood too.
        let checks = manual_checks_of(&review_json(r#","manualChecks":["in a browser"]"#));
        assert_eq!(checks, ["in a browser"]);
        let bad = review_json(r#","manual_checks":"not a list""#);
        assert!(parse(AgentStage::Review, &bad).is_err());
    }

    #[test]
    fn manual_checks_are_cleaned_and_bounded() {
        let many: Vec<String> = (0..MAX_CHECKS + 30)
            .map(|n| format!("\"check {n}\""))
            .collect();
        let text = review_json(&format!(r#","manual_checks":[{}]"#, many.join(",")));
        let checks = manual_checks_of(&text);
        assert_eq!(checks.len(), MAX_CHECKS);
        assert_eq!(checks.first().map(String::as_str), Some("check 0"));

        let long = "é".repeat(MAX_CHECK_CHARS + 50);
        let text = review_json(&format!(
            r#","manual_checks":["  a\n\n## heading\u0007\u001b[31m\ttab ","", "   ", "dup", "dup", "{long}"]"#
        ));
        let checks = manual_checks_of(&text);
        // One line each: a newline cannot start a heading or a list item in the PR.
        assert_eq!(checks[0], "a ## heading [31m tab");
        assert!(checks.iter().all(|c| !c.chars().any(char::is_control)));
        assert_eq!(checks[1], "dup");
        assert_eq!(checks.len(), 3);
        assert_eq!(checks[2].chars().count(), MAX_CHECK_CHARS + 1);
        assert!(checks[2].ends_with('…'));
    }

    fn report(verdict: ReviewVerdict, problems: &[&str], checks: &[&str]) -> ReviewReport {
        ReviewReport {
            verdict,
            summary: "Wrong in two places.".into(),
            problems: problems.iter().map(|s| (*s).to_owned()).collect(),
            manual_checks: checks.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    #[test]
    fn the_pr_body_lists_the_manual_checks_as_a_checklist() {
        let r = report(
            ReviewVerdict::Approved,
            &[],
            &["Run it against the real account", "Open it in a browser"],
        );
        let body = pr_body(None, "Did it.", "Approved.\nlooks good", Some(&r));
        assert!(
            body.contains("## Review\n\nApproved.\nlooks good\n"),
            "{body}"
        );
        assert!(
            body.ends_with(
                "## To verify manually\n\nThe review could not check these from its environment:\n\n\
                 - [ ] Run it against the real account\n- [ ] Open it in a browser\n"
            ),
            "{body}"
        );
        assert!(!body.contains("open points"));
        // Nothing to check by hand: no section.
        let none = report(ReviewVerdict::Approved, &[], &[]);
        let body = pr_body(None, "Did it.", "Approved.", Some(&none));
        assert!(!body.contains("manually"), "{body}");
        assert_eq!(
            pr_body(None, "Did it.", "Approved.", None),
            "## Summary\n\nDid it.\n\n## Review\n\nApproved.\n"
        );
        assert_eq!(pr_body(None, "", "", None), "");
    }

    #[test]
    fn a_pr_approved_anyway_says_what_stays_open() {
        let r = report(
            ReviewVerdict::ApprovedAnyway,
            &["no test for the retry", "wrong status code"],
            &["Try the real login"],
        );
        let body = pr_body(
            None,
            "Did it.",
            "Not approved.\nWrong in two places.",
            Some(&r),
        );
        assert!(
            body.contains("## Review not approved: open points\n\n"),
            "{body}"
        );
        assert!(body.contains("approved anyway by the user"), "{body}");
        assert!(
            body.contains("Wrong in two places.\n\n- no test for the retry\n- wrong status code\n"),
            "{body}"
        );
        assert!(body.contains("## To verify manually"), "{body}");
        assert!(body.contains("- [ ] Try the real login"), "{body}");
        // The review text is not printed twice.
        assert!(!body.contains("## Review\n"), "{body}");
        assert_eq!(body.matches("Wrong in two places.").count(), 1, "{body}");
    }
}
