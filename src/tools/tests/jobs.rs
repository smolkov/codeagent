//! Background commands: `run_command` with `background`, and
//! `command_output` (RFC 0046).

use std::time::Duration;

use nix::sys::signal::kill;
use nix::unistd::Pid;
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::Fixture;
use crate::tools::jobs::{End, last_started, output_args};

async fn start(f: &Fixture, command: &str) -> crate::tools::ToolOutput {
    f.run(
        "run_command",
        json!({"command": command, "background": true}),
    )
    .await
}

async fn read(f: &Fixture, id: &str, stop: bool, wait_s: u64) -> crate::tools::ToolOutput {
    f.env
        .jobs
        .output(id, stop, wait_s, &CancellationToken::new())
        .await
}

/// Whether a process with this id still runs (or is a zombie not yet
/// reaped by anyone but us).
fn alive(pid: i32) -> bool {
    kill(Pid::from_raw(pid), None).is_ok()
}

#[tokio::test]
async fn start_read_and_stop() {
    let f = Fixture::new();
    let out = start(&f, "for i in 1 2 3; do echo line$i; done; sleep 30").await;
    assert!(!out.is_error, "{}", out.text);
    assert_eq!(
        out.text,
        "started bg1: for i in 1 2 3; do echo line$i; done; sleep 30\nline1\nline2\nline3\nrunning; read it with command_output id = bg1"
    );
    let out = read(&f, "bg1", false, 0).await;
    assert_eq!(out.text, "(no new output)\nrunning");
    let out = read(&f, "bg1", true, 0).await;
    assert!(!out.is_error, "{}", out.text);
    assert_eq!(out.text, "(no new output)\nstopped: killed by signal 15");
    // Ended commands stay readable.
    let out = read(&f, "bg1", false, 0).await;
    assert_eq!(out.text, "(no new output)\nkilled by signal 15");
    assert!(out.is_error);
}

#[tokio::test]
async fn a_command_that_ends_at_once() {
    let f = Fixture::new();
    let out = start(&f, "echo done").await;
    assert_eq!(out.text, "started bg1: echo done\ndone\nexit code 0");
    assert!(!out.is_error);
    let out = start(&f, "exit 3").await;
    assert_eq!(out.text, "started bg2: exit 3\nexit code 3");
    assert!(out.is_error);
}

#[tokio::test]
async fn reads_give_only_new_output_and_wait() {
    let f = Fixture::new();
    let out = start(&f, "echo a; sleep 2.5; echo b; sleep 30").await;
    assert!(out.text.contains("\na\nrunning"), "{}", out.text);
    let out = read(&f, "bg1", false, 5).await;
    assert_eq!(out.text, "b\nrunning");
    // Nothing new: wait_s returns after its time.
    let started = std::time::Instant::now();
    let out = read(&f, "bg1", false, 1).await;
    assert_eq!(out.text, "(no new output)\nrunning");
    assert!(started.elapsed() >= Duration::from_millis(900));
    f.env.jobs.stop_all().await;
}

/// Independent of the runner's speed: the read comes once the job has
/// taken in all output, so the count of bytes left out is exact (a slow
/// macOS runner read mid-stream before).
#[tokio::test]
async fn only_the_last_mib_is_kept() {
    let f = Fixture::new();
    start(
        &f,
        "sleep 2.5; head -c 3000000 /dev/zero | tr '\\0' x; echo; sleep 30",
    )
    .await;
    // 3 000 000 `x` and the newline.
    let total = 3_000_001;
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while f
        .env
        .jobs
        .infos()
        .iter()
        .find(|j| j.id == "bg1")
        .map(|j| j.bytes)
        != Some(total)
    {
        assert!(
            std::time::Instant::now() < deadline,
            "the output never ended: {:?}",
            f.env.jobs.infos()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let out = read(&f, "bg1", false, 0).await;
    let first = out.text.lines().next().unwrap_or_default();
    assert!(
        first.starts_with("… 1 951 425 bytes left out since the last read"),
        "{first}"
    );
    f.env.jobs.stop_all().await;
}

#[tokio::test]
async fn at_most_four_run() {
    let f = Fixture::new();
    for _ in 0..4 {
        assert!(!start(&f, "sleep 30").await.is_error);
    }
    let out = start(&f, "sleep 30").await;
    assert!(out.is_error);
    assert!(
        out.text
            .starts_with("4 background commands run already: bg1 (sleep 30), bg2"),
        "{}",
        out.text
    );
    // One stopped: room for the next.
    read(&f, "bg2", true, 0).await;
    assert!(start(&f, "sleep 30").await.text.starts_with("started bg5"));
    f.env.jobs.stop_all().await;
}

#[tokio::test]
async fn errors() {
    let f = Fixture::new();
    let out = read(&f, "bg9", false, 0).await;
    assert_eq!(
        out.text,
        "no background command bg9: none were started in this session"
    );
    start(&f, "echo x").await;
    let out = read(&f, "bg9", false, 0).await;
    assert_eq!(out.text, "no background command bg9: this session has bg1");
    let e = f.failed(
        "run_command",
        json!({"command": "sleep 1", "background": true, "timeout_s": 5}),
    );
    assert_eq!(
        e,
        "timeout_s does not apply to a background command; stop it with command_output"
    );
    assert_eq!(
        output_args(&json!({"id": "bg1", "wait_s": 61})).unwrap_err(),
        "wait_s must be 0–60, not 61"
    );
    assert_eq!(
        output_args(&json!({"id": " bg1 ", "stop": true})).unwrap(),
        ("bg1".to_owned(), true, 0)
    );
}

#[tokio::test]
async fn cancelling_the_turn_while_starting_stops_it() {
    let f = Fixture::new();
    let cancel = CancellationToken::new();
    cancel.cancel();
    let call = f.ready(
        "run_command",
        json!({"command": "sleep 30", "background": true}),
    );
    call.run(&f.env, cancel).await;
    let infos = f.env.jobs.infos();
    assert_eq!(infos.len(), 1);
    assert!(
        matches!(infos[0].end, Some(End::Signal(_))),
        "{:?}",
        infos[0]
    );
}

#[tokio::test]
async fn they_end_with_the_session() {
    let f = Fixture::new();
    let out = start(&f, "echo $$; sleep 30").await;
    let pid: i32 = out.text.lines().nth(1).unwrap().parse().unwrap();
    assert!(alive(pid));
    f.env.jobs.stop_all().await;
    assert!(!alive(pid));

    // Dropped without stop_all: SIGKILL.
    let g = Fixture::new();
    let out = start(&g, "echo $$; sleep 30").await;
    let pid: i32 = out.text.lines().nth(1).unwrap().parse().unwrap();
    drop(g);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!alive(pid));
}

#[tokio::test]
async fn ids_go_on_after_a_resume() {
    let f = Fixture::new();
    f.env.jobs.continue_after(5);
    assert!(
        start(&f, "true")
            .await
            .text
            .starts_with("started bg6: true")
    );
    let result = |text: &str| {
        crate::events::SessionEvent::ToolCall(crate::events::ToolCallEvent {
            details: None,
            id: "c".into(),
            name: "run_command".into(),
            state: crate::events::CallState::Done,
            summary: None,
            arguments: json!({}),
            output: None,
            result: Some(crate::events::CallResult {
                text: text.into(),
                is_error: false,
            }),
        })
    };
    let log = [
        result("started bg3: x\nrunning"),
        result("started bg12: y\nexit code 0"),
        result("x\nexit code 0"),
    ];
    assert_eq!(last_started(&log), 12);
}
