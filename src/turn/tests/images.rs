//! Models that refuse images (RFC 0034).

use super::*;
use crate::image::{Image, Numbered, fixtures};

fn with_image(text: &str) -> UserInput {
    UserInput {
        text: format!("{text} [Image #1]"),
        images: vec![Numbered {
            number: 1,
            image: Image::from_bytes(fixtures::png(4, 3)).unwrap(),
        }],
    }
}

fn refusal() -> Step {
    Step::Events(vec![Err(ProviderError::new(
        ErrorKind::InvalidRequest,
        "HTTP 400: {\"object\":\"error\",\"message\":\"Image input is not enabled \
         for this model\",\"code\":\"3051\"}",
    ))])
}

fn errors(events: &[SessionEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::Error { message } => Some(message.clone()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_refused_image_becomes_a_note_from_then_on() {
    let mut f = Fixture::new(vec![refusal(), say("ok"), say("ok")]);
    let (end, events) = f
        .turn_input(
            with_image("look"),
            &no_questions(),
            CancellationToken::new(),
        )
        .await;
    assert_eq!(end.reason, EndReason::Failed);
    let errors = errors(&events);
    assert_eq!(errors.len(), 1);
    assert!(errors[0].starts_with("HTTP 400: "), "{}", errors[0]);
    assert!(
        errors[0].ends_with(
            "\ntest/m refused the image; this session sends images to it as notes from \
             now on. If the model does not read images, set `images = false` in \
             [providers.test.models.m]."
        ),
        "{}",
        errors[0]
    );
    assert!(f.requests()[0].images);

    // The image stays in the history, but the next turn works.
    let (end, _) = f.turn("again", &no_questions()).await;
    assert_eq!(end.reason, EndReason::Done);
    assert!(!f.requests()[1].images);

    // A new image is said to go as a note.
    let (end, events) = f
        .turn_input(
            with_image("this one"),
            &no_questions(),
            CancellationToken::new(),
        )
        .await;
    assert_eq!(end.reason, EndReason::Done);
    assert!(!f.requests()[2].images);
    assert!(
        notices(&events).contains(
            &"test/m refused images earlier in this session; they are sent as notes".into()
        )
    );
}

#[tokio::test]
async fn another_rejection_keeps_the_images() {
    let other = ProviderError::new(ErrorKind::InvalidRequest, "HTTP 400: bad temperature");
    let mut f = Fixture::new(vec![Step::Events(vec![Err(other)]), say("ok")]);
    let (_, events) = f
        .turn_input(
            with_image("look"),
            &no_questions(),
            CancellationToken::new(),
        )
        .await;
    assert_eq!(
        errors(&events),
        vec!["HTTP 400: bad temperature".to_owned()]
    );
    f.turn("again", &no_questions()).await;
    assert!(f.requests()[1].images);
}

#[tokio::test]
async fn a_rejection_without_images_gets_no_hint() {
    let mut f = Fixture::new(vec![refusal(), say("ok")]);
    let (_, events) = f.turn("hi", &no_questions()).await;
    assert!(!errors(&events)[0].contains("refused the image"));
    let (_, events) = f
        .turn_input(
            with_image("look"),
            &no_questions(),
            CancellationToken::new(),
        )
        .await;
    assert!(f.requests()[1].images);
    assert!(
        notices(&events)
            .contains(&"images are sent as they are; secrets in them are not hidden".into())
    );
}

// Images from `generate_image` back to the model (RFC 0047).

/// A fixture with a fake image model that makes one PNG, and a model
/// that reads images or not.
fn with_image_model(reads_images: bool) -> Fixture {
    use crate::provider::images::{Generated, ImageAnswer, ImageProvider, fake::FakeImages};
    let mut f = Fixture::new(vec![
        calls(&[(
            "c1",
            "generate_image",
            json!({"prompt": "a plane", "path": "plane.png"}),
        )]),
        say("done"),
    ]);
    let fake: Arc<dyn ImageProvider> = Arc::new(FakeImages::new(vec![Ok(ImageAnswer {
        images: vec![Generated::check(fixtures::png(64, 64)).unwrap()],
        input_tokens: 5,
        output_tokens: 100,
    })]));
    f.agent.env.images = Some(Arc::new(crate::tools::generate_image::ImageEnv {
        provider: fake,
        model: "img/draw".into(),
        api: crate::config::Api::OpenAiCompatible,
    }));
    let (provider, mut model, name) = f.agent.model.get_named();
    model.images = reads_images;
    f.agent.model.set(provider, model, name);
    f
}

#[tokio::test]
async fn a_made_image_goes_back_to_a_model_that_reads_images() {
    let mut f = with_image_model(true);
    let asker = TestAsker::answers(vec![Answer::Allow]);
    let (end, events) = f.turn("draw a plane", &asker).await;
    assert_eq!(end.reason, EndReason::Done);
    assert!(f.root.join("plane.png").is_file());
    // The tool is offered, and the next request has the image after the
    // result.
    let requests = f.requests();
    assert!(requests[0].tools.iter().any(|t| t.name == "generate_image"));
    let last = requests[1].messages.last().unwrap().clone();
    assert!(
        matches!(last.content[0], Block::ToolResult { .. }),
        "{last:?}"
    );
    assert!(
        matches!(&last.content[1], Block::Text { text } if text.starts_with("The image generate_image made")),
        "{last:?}"
    );
    assert!(
        matches!(&last.content[2], Block::Image(i) if i.width == 64),
        "{last:?}"
    );
    // What was made is counted, apart from the chat model's usage.
    assert!(events.iter().any(|e| matches!(
        e,
        SessionEvent::ImagesMade { model, images: 1, output_tokens: 100, .. } if model == "img/draw"
    )));
}

#[tokio::test]
async fn a_model_without_images_gets_the_text_only() {
    let mut f = with_image_model(false);
    let asker = TestAsker::answers(vec![Answer::Allow]);
    let (end, _) = f.turn("draw a plane", &asker).await;
    assert_eq!(end.reason, EndReason::Done);
    let last = f.requests()[1].messages.last().unwrap().clone();
    assert_eq!(last.content.len(), 1, "{last:?}");
}

#[tokio::test]
async fn without_an_image_model_the_tool_is_not_offered() {
    let mut f = Fixture::new(vec![say("hi")]);
    f.turn("hello", &no_questions()).await;
    assert!(
        !f.requests()[0]
            .tools
            .iter()
            .any(|t| t.name == "generate_image")
    );
}
