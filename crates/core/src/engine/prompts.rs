//! What the engine says to the agents, and how it reads what they answer.
//!
//! Prompts are English; the agent is told to answer in the language of the task. A stage
//! that must hand structured data to the next one ends its last message with one fenced
//! `json` block. The parser tolerates text around the block and is strict about the types
//! inside it and about sizes.

use serde::Deserialize;

use crate::model::{AgentStage, Item, ItemBody, Plan};

const MAX_BLOCK: usize = 256 * 1024;
const MAX_LIST: usize = 200;
const MAX_TEXT: usize = 20_000;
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
{"approved": true, "problems": [], "summary": "your verdict in a few lines"}
```"#;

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
        AgentStage::Implementation => out.push_str(&format!(
            "Carry out the plan in the working directory: edit files and run commands, and \
             run the tests that apply. Do not commit and do not push: the application commits \
             for you. End your last message with exactly one fenced json block of this \
             shape, and nothing after it:\n{IMPLEMENTATION_SHAPE}\n"
        )),
        AgentStage::Review => {
            let base = input.merge_base.unwrap_or("the default branch");
            out.push_str(&format!(
                "Review the change made for this task. See it with `git diff {base}..HEAD` \
                 (and `git log {base}..HEAD`). Ignore uncommitted files. You may run the \
                 tests, but do not change any file. Approve only if the change does what the \
                 task asks and is correct. End your last message with exactly one fenced json \
                 block of this shape, and nothing after it:\n{REVIEW_SHAPE}\n"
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

pub(crate) fn pr_body(plan: Option<&Plan>, summary: &str, review: &str) -> String {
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
    if !review.trim().is_empty() {
        out.push_str("## Review\n\n");
        out.push_str(review.trim());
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
    #[serde(default)]
    summary: String,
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
}
