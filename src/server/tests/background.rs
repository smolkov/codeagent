//! Background commands in a server session: listed by `session_status`,
//! stopped by `stop_command`, ended with the session (RFC 0046).

use nix::sys::signal::kill;
use nix::unistd::Pid;

use super::*;

fn background_call(id: &str, command: &str) -> Step {
    Step::Events(vec![
        Ok(Event::ToolCallStart {
            id: id.into(),
            name: "run_command".into(),
        }),
        Ok(Event::ToolCallEnd {
            id: id.into(),
            arguments: json!({"command": command, "background": true}),
            signature: None,
        }),
        Ok(Event::Done {
            stop_reason: StopReason::ToolUse,
        }),
    ])
}

/// Starts `echo $$; sleep 30` in the background in session `s` and returns
/// the shell's pid.
async fn start(c: &mut Client) -> i32 {
    send(c, "s", "start a server").await;
    let q = question(c).await;
    answer(c, "s", &q.id, Answer::Allow).await.unwrap();
    let (text, _) = until(c, |e, _| match e {
        SessionEvent::ToolCall(call) if call.state.is_final() => {
            call.result.as_ref().map(|r| r.text.clone())
        }
        _ => None,
    })
    .await;
    assert!(text.starts_with("started bg"), "{text}");
    assert_eq!(turn_end(c).await, EndReason::Done);
    text.lines().nth(1).unwrap().parse().unwrap()
}

fn alive(pid: i32) -> bool {
    kill(Pid::from_raw(pid), None).is_ok()
}

#[tokio::test]
async fn listed_stopped_and_ended_with_the_session() {
    let script = Script::new(vec![
        background_call("c1", "echo $$; sleep 30"),
        say("started"),
        background_call("c2", "echo $$; sleep 30"),
        say("started again"),
    ]);
    let fx = Fixture::start(vec![script]).await;
    let mut c = fx.client("tui", true).await;
    new_session(&mut c, &fx.ws, Some("s")).await;
    attach(&mut c, "s").await;

    let first = start(&mut c).await;
    assert!(alive(first));
    let status = session_status(&mut c, "s").await;
    assert_eq!(status.background.len(), 1);
    assert_eq!(status.background[0].id, "bg1");
    assert_eq!(status.background[0].end, None);

    // The user stops it from the status box.
    c.request(Request::StopCommand {
        session: "s".into(),
        id: "bg1".into(),
    })
    .await
    .unwrap();
    assert!(!alive(first));
    let status = session_status(&mut c, "s").await;
    assert!(status.background[0].end.is_some());
    let e = c
        .request(Request::StopCommand {
            session: "s".into(),
            id: "bg1".into(),
        })
        .await
        .unwrap_err();
    assert!(
        e.to_string()
            .contains("s has no running background command bg1"),
        "{e}"
    );

    // The turn ended; the command did not. Killing the session ends it.
    let second = start(&mut c).await;
    assert!(alive(second));
    c.request(Request::Kill {
        session: "s".into(),
    })
    .await
    .unwrap();
    assert!(!alive(second));
    fx.stop().await;
}

#[tokio::test]
async fn a_server_stop_ends_them() {
    let script = Script::new(vec![background_call("c1", "echo $$; sleep 30"), say("ok")]);
    let fx = Fixture::start(vec![script]).await;
    let mut c = fx.client("tui", true).await;
    new_session(&mut c, &fx.ws, Some("s")).await;
    attach(&mut c, "s").await;
    let pid = start(&mut c).await;
    assert!(alive(pid));
    fx.stop().await;
    assert!(!alive(pid));
}
