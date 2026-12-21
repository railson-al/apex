// Integration tests are not recognised as test code by clippy.toml.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::path::Path;
use std::time::Duration;

use apex_core::terminal::{Terminal, TerminalEvent};
use tokio::sync::mpsc;
use tokio::time::timeout;

const LONG: Duration = Duration::from_secs(20);
const SH: &str = "/bin/sh";

async fn open(out_capacity: usize) -> (Terminal, mpsc::Receiver<TerminalEvent>) {
    let (tx, rx) = mpsc::channel(out_capacity);
    let term = Terminal::open_shell(Path::new(SH), &std::env::temp_dir(), 80, 24, tx)
        .await
        .unwrap();
    (term, rx)
}

/// Collects output until `done` is true for all of it. False when the terminal closes first.
async fn until(
    rx: &mut mpsc::Receiver<TerminalEvent>,
    seen: &mut String,
    done: impl Fn(&str) -> bool,
) -> bool {
    timeout(LONG, async {
        while !done(seen) {
            match rx.recv().await {
                Some(TerminalEvent::Output(text)) => seen.push_str(&text),
                Some(TerminalEvent::Closed) | None => return false,
            }
        }
        true
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn runs_commands_and_decodes_text() {
    let (term, mut rx) = open(64).await;
    let mut seen = String::new();
    // The typed text is echoed with `$((1+1))`; only the result has the 2.
    term.write(b"printf 'caf\\303\\251 %s\\n' $((1+1))\n")
        .unwrap();
    assert!(
        until(&mut rx, &mut seen, |s| s.contains("café 2")).await,
        "{seen:?}"
    );
    term.close().await;
}

#[tokio::test]
async fn long_unicode_output_survives_chunk_boundaries() {
    let (term, mut rx) = open(64).await;
    let mut seen = String::new();
    term.write("yes 'é€😀' | head -n 20000; echo done$((1+1))\n".as_bytes())
        .unwrap();
    assert!(until(&mut rx, &mut seen, |s| s.contains("done2")).await);
    assert_eq!(
        seen.matches("é€😀").count(),
        20000 + 1,
        "typed echo adds one"
    );
    assert!(!seen.contains('\u{FFFD}'));
    term.close().await;
}

#[tokio::test]
async fn resize_reaches_the_program() {
    let (term, mut rx) = open(64).await;
    let mut seen = String::new();
    term.write(b"stty size\n").unwrap();
    assert!(
        until(&mut rx, &mut seen, |s| s.contains("24 80")).await,
        "{seen:?}"
    );
    term.resize(100, 40).unwrap();
    term.write(b"stty size\n").unwrap();
    assert!(
        until(&mut rx, &mut seen, |s| s.contains("40 100")).await,
        "{seen:?}"
    );
    assert!(term.resize(0, 10).is_err());
    term.close().await;
}

#[tokio::test]
async fn output_before_anyone_reads_is_kept() {
    let (term, mut rx) = open(64).await;
    term.write(b"echo early$((1+1))\n").unwrap();
    // Let the output pile up in the channel before the first read.
    tokio::task::yield_now().await;
    let mut seen = String::new();
    assert!(until(&mut rx, &mut seen, |s| s.contains("early2")).await);
    term.close().await;
}

#[tokio::test]
async fn exit_sends_closed_last() {
    let (term, mut rx) = open(64).await;
    term.write(b"exit\n").unwrap();
    let mut seen = String::new();
    assert!(!until(&mut rx, &mut seen, |_| false).await);
    assert!(rx.try_recv().is_err(), "Closed is the last event");
    term.close().await;
}

#[tokio::test]
async fn a_flood_waits_for_the_reader() {
    // Capacity 1 and nobody reading: `yes` must stall, not grow memory.
    let (term, mut rx) = open(1).await;
    term.write(b"yes\n").unwrap();
    let first = timeout(LONG, rx.recv()).await.unwrap();
    assert!(matches!(first, Some(TerminalEvent::Output(_))));
    term.close().await;
}

fn alive(pid: i32) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        // "pid (name) S ..." and Z is a zombie, which is dead for us.
        Ok(stat) => stat
            .rsplit(')')
            .next()
            .is_some_and(|rest| !rest.trim_start().starts_with('Z')),
        Err(_) => false,
    }
}

#[tokio::test]
async fn closing_kills_background_children() {
    let (term, mut rx) = open(64).await;
    let mut seen = String::new();
    term.write(b"sleep 1000 &\n").unwrap();
    term.write(b"echo bg$!x\n").unwrap();
    assert!(
        until(&mut rx, &mut seen, |s| s.contains("bg")
            && s.rfind("bg").is_some_and(
                |i| s[i..].contains('x') && s[i + 2..].starts_with(|c: char| c.is_ascii_digit())
            ))
        .await,
        "{seen:?}"
    );
    let at = seen.rfind("bg").unwrap() + 2;
    let pid: i32 = seen[at..].split('x').next().unwrap().parse().unwrap();
    assert!(alive(pid));
    term.write(b"sleep 1001\n").unwrap();
    term.close().await;
    // Closed arrives when nothing holds the terminal any more. Dying takes a moment more.
    timeout(LONG, async {
        while alive(pid) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}
