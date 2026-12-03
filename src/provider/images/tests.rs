use super::*;
use crate::image::fixtures;

fn request() -> ImageRequest {
    ImageRequest {
        prompt: "a paper plane".into(),
        size: Size::Square,
        count: 2,
        background: None,
        format: Kind::Png,
        references: Vec::new(),
        mask: None,
    }
}

#[test]
fn sizes_and_backgrounds() {
    for text in ["1024x1024", "1536x1024", "1024x1536"] {
        assert_eq!(Size::parse(text).unwrap().text(), text);
    }
    assert_eq!(Size::parse("512x512"), None);
    assert_eq!(Size::Landscape.aspect(), "3:2");
    assert_eq!(
        Background::parse("transparent"),
        Some(Background::Transparent)
    );
    assert_eq!(Background::parse("none"), None);
}

#[test]
fn openai_generation_sends_options_only_when_set() {
    let body = openai_generation("gpt-image-1", &request());
    assert_eq!(
        body,
        json!({"model": "gpt-image-1", "prompt": "a paper plane", "n": 2, "size": "1024x1024"})
    );
    let mut r = request();
    r.background = Some(Background::Transparent);
    r.format = Kind::Webp;
    let body = openai_generation("m", &r);
    assert_eq!(body["background"], "transparent");
    assert_eq!(body["output_format"], "webp");
}

#[test]
fn openai_answers() {
    let png = fixtures::png(1024, 1024);
    let answer = json!({
        "data": [{"b64_json": image::base64(&png)}],
        "usage": {"input_tokens": 12, "output_tokens": 4160},
    });
    let out = openai_answer(&answer).unwrap();
    assert_eq!(out.images.len(), 1);
    assert_eq!(
        (
            out.images[0].kind,
            out.images[0].width,
            out.input_tokens,
            out.output_tokens
        ),
        (Kind::Png, 1024, 12, 4160)
    );
    // Not an image, invalid base64.
    let text = json!({"data": [{"b64_json": image::base64(b"<html>no</html>")}]});
    assert!(
        openai_answer(&text)
            .unwrap_err()
            .message
            .contains("not an image")
    );
    let broken = json!({"data": [{"b64_json": "%%%"}]});
    assert!(
        openai_answer(&broken)
            .unwrap_err()
            .message
            .contains("base64")
    );
    // A URL is left to the caller.
    let url = json!({"data": [{"url": "https://x/1.png"}]});
    assert!(openai_answer(&url).unwrap().images.is_empty());
}

#[test]
fn too_large_or_unreadable_images_are_refused() {
    let mut big = fixtures::png(10, 10);
    big.resize(MAX_IMAGE + 1, 0);
    assert!(
        Generated::check(big)
            .unwrap_err()
            .message
            .contains("more than 20.0 MB")
    );
    let gif = fixtures::gif(10, 10);
    assert!(Generated::check(gif).is_err());
    let mut cut = fixtures::png(10, 10);
    cut.truncate(12);
    assert!(Generated::check(cut).is_err());
}

#[test]
fn edits_are_multipart_with_the_files() {
    let mut r = request();
    r.count = 1;
    r.references = vec![
        Input {
            kind: Kind::Png,
            bytes: fixtures::png(4, 4),
        },
        Input {
            kind: Kind::Jpeg,
            bytes: fixtures::jpeg(4, 4),
        },
    ];
    r.mask = Some(Input {
        kind: Kind::Png,
        bytes: fixtures::png(4, 4),
    });
    let body = openai_edit("gpt-image-1", &r);
    let boundary = body
        .content_type
        .strip_prefix("multipart/form-data; boundary=")
        .unwrap()
        .to_owned();
    let text = String::from_utf8_lossy(&body.bytes);
    assert!(text.starts_with(&format!("--{boundary}\r\n")), "{text}");
    assert!(text.ends_with(&format!("--{boundary}--\r\n")), "{text}");
    for part in [
        "name=\"model\"\r\n\r\ngpt-image-1\r\n",
        "name=\"prompt\"\r\n\r\na paper plane\r\n",
        "name=\"n\"\r\n\r\n1\r\n",
        "name=\"image[]\"; filename=\"image-1.png\"\r\nContent-Type: image/png\r\n",
        "name=\"image[]\"; filename=\"image-2.jpg\"\r\nContent-Type: image/jpeg\r\n",
        "name=\"mask\"; filename=\"mask.png\"",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    // One reference image goes as `image`.
    r.references.truncate(1);
    r.mask = None;
    let text = String::from_utf8_lossy(&openai_edit("m", &r).bytes).into_owned();
    assert!(
        text.contains("name=\"image\"; filename=\"image-1.png\""),
        "{text}"
    );
}

#[test]
fn the_boundary_is_not_in_a_part() {
    // A prompt that holds the first boundary gets another one.
    let first = multipart(&[("prompt", "x".into())], &[]).content_type;
    let boundary = first
        .strip_prefix("multipart/form-data; boundary=")
        .unwrap();
    let body = multipart(
        &[("prompt", "x".into()), ("other", boundary.to_owned())],
        &[],
    );
    let second = body
        .content_type
        .strip_prefix("multipart/form-data; boundary=")
        .unwrap();
    let text = String::from_utf8_lossy(&body.bytes);
    assert_eq!(text.matches(second).count(), 3, "{text}");
}

#[test]
fn gemini_body_and_answers() {
    let mut r = request();
    r.size = Size::Portrait;
    r.references = vec![Input {
        kind: Kind::Png,
        bytes: fixtures::png(2, 2),
    }];
    let body = gemini_body(&r);
    assert_eq!(
        body["generationConfig"]["responseModalities"],
        json!(["IMAGE"])
    );
    assert_eq!(
        body["generationConfig"]["imageConfig"]["aspectRatio"],
        "2:3"
    );
    let parts = body["contents"][0]["parts"].as_array().unwrap();
    assert_eq!(parts[0]["inlineData"]["mimeType"], "image/png");
    assert_eq!(parts[1]["text"], "a paper plane");

    let png = fixtures::png(1024, 1024);
    let answer = json!({
        "candidates": [{"content": {"parts": [
            {"text": "Here it is."},
            {"inlineData": {"mimeType": "image/png", "data": image::base64(&png)}},
        ]}}],
        "usageMetadata": {"promptTokenCount": 9, "candidatesTokenCount": 1290},
    });
    let out = gemini_answer(&answer).unwrap();
    assert_eq!(
        (out.images.len(), out.input_tokens, out.output_tokens),
        (1, 9, 1290)
    );
    // A refusal is an error with its reason, not a retry.
    let refused = json!({"candidates": [{"finishReason": "IMAGE_SAFETY",
        "content": {"parts": [{"text": "I can't make that."}]}}]});
    let e = gemini_answer(&refused).unwrap_err();
    assert_eq!(e.kind, ErrorKind::InvalidRequest);
    assert_eq!(
        e.message,
        "the provider made no image: IMAGE_SAFETY: I can't make that."
    );
    let blocked = json!({"promptFeedback": {"blockReason": "PROHIBITED_CONTENT"}});
    assert!(
        gemini_answer(&blocked)
            .unwrap_err()
            .message
            .ends_with("PROHIBITED_CONTENT")
    );
}
