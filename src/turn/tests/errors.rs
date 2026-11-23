//! Provider errors, streams that end early, context too long, `max_tokens`,
//! busy providers.

use super::*;

#[tokio::test]
async fn provider_error_before_the_stream() {
    let auth = ProviderError::new(ErrorKind::Auth, "anthropic: invalid API key");
    let mut f = Fixture::new(vec![Step::Events(vec![Err(auth)]), say("hello")]);
    let (end, events) = f.turn("hi", &no_questions()).await;
    assert_eq!(end.reason, EndReason::Failed);
    assert!(events.contains(&SessionEvent::Error {
        message: "anthropic: invalid API key".into()
    }));
    assert_eq!(f.messages(), [Message::user("hi")]);

    // The session goes on with the next message.
    let (end, _) = f.turn("hi again", &no_questions()).await;
    assert_eq!(end.reason, EndReason::Done);
    assert_eq!(f.messages().len(), 3);
}

#[tokio::test]
async fn provider_error_during_the_stream() {
    let mut events = vec![text("Half an")];
    events.extend(call("c1", "list_files", json!({})));
    events.push(Err(ProviderError::new(
        ErrorKind::Network,
        "connection reset",
    )));
    let mut f = Fixture::new(vec![Step::Events(events)]);
    let (end, events) = f.turn("hi", &no_questions()).await;
    assert_eq!(end.reason, EndReason::Failed);
    assert_eq!(
        f.messages(),
        [Message::user("hi"), Message::assistant("Half an")]
    );
    let call = events
        .iter()
        .rev()
        .find_map(|e| match e {
            SessionEvent::ToolCall(c) if c.state.is_final() => Some(c.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(call.state, CallState::Error);
    assert_eq!(
        call.result.unwrap().text,
        "not run: the answer broke off: connection reset"
    );
}

#[tokio::test]
async fn stream_without_done() {
    let mut f = Fixture::new(vec![Step::Events(vec![text("hm")])]);
    let (end, events) = f.turn("hi", &no_questions()).await;
    assert_eq!(end.reason, EndReason::Failed);
    assert!(events.contains(&SessionEvent::Error {
        message: "the answer ended without Done".into()
    }));
}

#[tokio::test]
async fn context_too_long() {
    let error = ProviderError::new(ErrorKind::ContextTooLong, "prompt is too long");
    let mut f = Fixture::new(vec![Step::Events(vec![Err(error)])]);
    let (end, events) = f.turn("hi", &no_questions()).await;
    assert_eq!(end.reason, EndReason::Failed);
    assert!(
        events.contains(&SessionEvent::Error {
            message: "the conversation is too long for Model One (200 000 tokens); \
                  start a new session"
                .into()
        })
    );
}

#[tokio::test]
async fn max_tokens_cuts_a_call() {
    let mut events = call("c1", "list_files", json!({}));
    events.push(Ok(Event::ToolCallStart {
        id: "c2".into(),
        name: "write_file".into(),
    }));
    events.push(Ok(Event::ToolCallArgsDelta {
        id: "c2".into(),
        json: "{\"path\": \"a".into(),
    }));
    events.extend(done(StopReason::MaxTokens));
    let mut f = Fixture::new(vec![Step::Events(events), say("ok")]);
    let (end, events) = f.turn("go", &no_questions()).await;
    assert_eq!(end.reason, EndReason::Done);
    assert_eq!(end.tool_calls, 1);
    assert_eq!(results(&f.messages()[2]).len(), 1);
    assert!(
        notices(&events)
            .contains(&"answer cut at max_output_tokens; the last tool call is left out".into())
    );
    assert!(final_states(&events).contains(&("c2".into(), CallState::Error)));
}

#[tokio::test]
async fn max_tokens_other_and_empty_answers() {
    let mut cut = vec![text("A long")];
    cut.extend(done(StopReason::MaxTokens));
    let mut other = vec![text("Stopped")];
    other.extend(done(StopReason::Other));
    let mut f = Fixture::new(vec![
        Step::Events(cut),
        Step::Events(other),
        Step::Events(done(StopReason::EndTurn)),
    ]);
    let (end, events) = f.turn("1", &no_questions()).await;
    assert_eq!(end.reason, EndReason::Done);
    assert_eq!(notices(&events), ["answer cut at max_output_tokens"]);
    let (_, events) = f.turn("2", &no_questions()).await;
    assert_eq!(notices(&events), ["the model stopped: other reason"]);
    let (end, events) = f.turn("3", &no_questions()).await;
    assert_eq!(end.reason, EndReason::Done);
    assert_eq!(notices(&events), ["the model gave an empty answer"]);
    // The empty answer is not in the history.
    assert_eq!(f.messages().len(), 5);
}

#[tokio::test]
async fn a_busy_provider_gets_a_hint_after_the_retries() {
    let busy = ProviderError::new(
        ErrorKind::Overloaded,
        "HTTP 429: Not enough capacity available for this request, please retry later. \
         (backend_out_of_capacity)",
    );
    let mut f = Fixture::new(vec![Step::Events(vec![Err(busy)])]);
    let (end, events) = f.turn("hi", &no_questions()).await;
    assert_eq!(end.reason, EndReason::Failed);
    assert!(
        events.contains(&SessionEvent::Error {
            message:
                "HTTP 429: Not enough capacity available for this request, please retry later. \
                  (backend_out_of_capacity)\nthe provider is busy; send the message again \
                  later, or raise max_retries in [providers.test]"
                    .into()
        })
    );
}
