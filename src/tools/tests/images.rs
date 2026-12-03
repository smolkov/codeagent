//! `generate_image` with a fake image provider (RFC 0047).

use super::*;
use crate::config::Api;
use crate::image::{Kind, fixtures};
use crate::provider::images::fake::FakeImages;
use crate::provider::images::{Generated, ImageAnswer, ImageProvider};
use crate::provider::{ErrorKind, ProviderError};
use crate::sync::lock;
use crate::tools::generate_image::ImageEnv;

fn png(width: u32) -> Generated {
    Generated::check(fixtures::png(width, width)).unwrap()
}

fn answer(images: Vec<Generated>) -> Result<ImageAnswer, ProviderError> {
    Ok(ImageAnswer {
        images,
        input_tokens: 10,
        output_tokens: 4000,
    })
}

/// A fixture whose session has an image model of `api`.
fn with_images(config: &str, api: Api, fake: FakeImages) -> (Fixture, Arc<FakeImages>) {
    let mut f = Fixture::with(config);
    let fake = Arc::new(fake);
    let provider: Arc<dyn ImageProvider> = fake.clone();
    f.env.images = Some(Arc::new(ImageEnv {
        provider,
        model: "openai/image".into(),
        api,
    }));
    (f, fake)
}

fn openai(fake: FakeImages) -> (Fixture, Arc<FakeImages>) {
    with_images(CONFIG, Api::OpenAiCompatible, fake)
}

#[test]
fn without_an_image_model_it_is_not_available() {
    let f = Fixture::new();
    let e = f.failed("generate_image", json!({"prompt": "x", "path": "a.png"}));
    assert!(e.contains("no [tools] image_model"), "{e}");
}

#[test]
fn it_asks_by_default_and_shows_the_prompt_model_and_files() {
    let (f, _) = openai(FakeImages::default());
    let call = f.ready(
        "generate_image",
        json!({"prompt": "flat icon of a paper plane", "path": "assets/send.png", "count": 2, "size": "1536x1024"}),
    );
    assert_eq!(call.action(), Action::Ask);
    assert_eq!(call.summary, "assets/send.png (+1 more) with openai/image");
    let Details::GenerateImage {
        paths,
        prompt,
        model,
        size,
        count,
        format,
        replaces,
        ..
    } = &call.details
    else {
        panic!("{:?}", call.details);
    };
    let files: Vec<&str> = paths.iter().map(|p| p.resolved.as_str()).collect();
    assert_eq!(files, ["assets/send.png", "assets/send-2.png"]);
    assert_eq!(prompt.text, "flat icon of a paper plane");
    assert_eq!(
        (
            model.as_str(),
            size.as_str(),
            *count,
            format.as_str(),
            *replaces
        ),
        ("openai/image", "1536x1024", 2, "PNG", false)
    );
    // "Always" proposes the tool's own rules, never `edit`, which does not
    // hold it.
    let rules: Vec<String> = call.proposals.iter().flatten().cloned().collect();
    assert_eq!(
        rules,
        [
            "generate_image(assets/send.png)",
            "generate_image(assets/**)",
            "generate_image(./**)"
        ]
    );
}

#[test]
fn the_scratch_directory_still_asks_and_edit_rules_do_not_allow_it() {
    let (f, _) = with_images(
        "[permissions.allow]\nedit = [\"**\"]\n",
        Api::OpenAiCompatible,
        FakeImages::default(),
    );
    let call = f.ready("generate_image", json!({"prompt": "x", "path": "a.png"}));
    assert_eq!(call.action(), Action::Ask);
    let (f, _) = with_images(
        "[permissions.allow]\ngenerate_image = [\"**\"]\n",
        Api::OpenAiCompatible,
        FakeImages::default(),
    );
    let call = f.ready("generate_image", json!({"prompt": "x", "path": "a.png"}));
    assert_eq!(call.action(), Action::Allow);
}

#[test]
fn git_and_paths_outside_are_denied() {
    let (f, _) = with_images(
        "[permissions.allow]\ngenerate_image = [\"**\"]\n",
        Api::OpenAiCompatible,
        FakeImages::default(),
    );
    let e = f.denied(
        "generate_image",
        json!({"prompt": "x", "path": ".git/hooks/a.png"}),
    );
    assert!(e.contains("files in .git change how git runs"), "{e}");
    let e = f.denied(
        "generate_image",
        json!({"prompt": "x", "path": "/tmp/elsewhere.png"}),
    );
    assert!(e.contains("outside"), "{e}");
}

#[test]
fn argument_checks() {
    let (f, _) = openai(FakeImages::default());
    for (args, expected) in [
        (json!({"prompt": "  ", "path": "a.png"}), "prompt is empty"),
        (
            json!({"prompt": "x".repeat(4001), "path": "a.png"}),
            "longer than 4000",
        ),
        (
            json!({"prompt": "x", "path": "a.png", "size": "512x512"}),
            "size must be",
        ),
        (
            json!({"prompt": "x", "path": "a.png", "count": 5}),
            "count must be 1–4",
        ),
        (
            json!({"prompt": "x", "path": "a.png", "background": "red"}),
            "background must be",
        ),
        (json!({"prompt": "x", "path": "a.gif"}), "not an image type"),
        (
            json!({"prompt": "x", "path": "a.png", "mask": "m.png"}),
            "mask needs images",
        ),
    ] {
        let e = f.failed("generate_image", args.clone());
        assert!(e.contains(expected), "{args}: {e}");
    }
    // No extension: a PNG.
    let call = f.ready("generate_image", json!({"prompt": "x", "path": "logo"}));
    assert_eq!(call.summary, "logo.png with openai/image");
    // Gemini makes PNG only, and takes no mask.
    let (g, _) = with_images(CONFIG, Api::Gemini, FakeImages::default());
    let e = g.failed("generate_image", json!({"prompt": "x", "path": "a.jpg"}));
    assert!(e.contains("use a .png path"), "{e}");
}

#[test]
fn an_existing_file_needs_overwrite() {
    let (f, _) = openai(FakeImages::default());
    f.write("a.png", "old");
    let e = f.failed("generate_image", json!({"prompt": "x", "path": "a.png"}));
    assert!(
        e.contains("exists; choose another path, or set overwrite"),
        "{e}"
    );
    let call = f.ready(
        "generate_image",
        json!({"prompt": "x", "path": "a.png", "overwrite": true}),
    );
    assert!(matches!(
        call.details,
        Details::GenerateImage { replaces: true, .. }
    ));
}

#[tokio::test]
async fn it_writes_the_files_and_returns_them_for_the_model() {
    let (f, fake) = openai(FakeImages::new(vec![answer(vec![png(1024), png(512)])]));
    let out = f
        .run(
            "generate_image",
            json!({"prompt": "a plane", "path": "img/send.png", "count": 2, "background": "transparent"}),
        )
        .await;
    assert!(!out.is_error, "{}", out.text);
    assert_eq!(
        out.text,
        "created img/send.png (PNG 1024×1024, 33 B) with openai/image\n\
         created img/send-2.png (PNG 512×512, 33 B) with openai/image"
    );
    assert_eq!(
        fs::read(f.root().join("img/send.png")).unwrap(),
        fixtures::png(1024, 1024)
    );
    assert!(f.root().join("img/send-2.png").is_file());
    assert_eq!(out.images.len(), 2);
    let made = out.made.unwrap();
    assert_eq!(
        (made.model.as_str(), made.images, made.output_tokens),
        ("openai/image", 2, 4000)
    );
    let asked = lock(&fake.asked);
    assert_eq!(asked[0].count, 2);
    assert_eq!(asked[0].prompt, "a plane");
    assert_eq!(asked[0].format, Kind::Png);
}

#[tokio::test]
async fn a_wrong_type_writes_nothing_and_an_error_is_the_result() {
    let jpeg = Generated::check(fixtures::jpeg(64, 64)).unwrap();
    let (f, _) = openai(FakeImages::new(vec![
        answer(vec![jpeg]),
        Err(ProviderError::new(
            ErrorKind::InvalidRequest,
            "HTTP 400: rejected by the safety system",
        )),
    ]));
    let out = f
        .run("generate_image", json!({"prompt": "x", "path": "a.png"}))
        .await;
    assert!(out.is_error);
    assert!(
        out.text
            .contains("made a JPEG image, not PNG; nothing was written"),
        "{}",
        out.text
    );
    assert!(!f.root().join("a.png").exists());
    let out = f
        .run("generate_image", json!({"prompt": "x", "path": "a.png"}))
        .await;
    assert_eq!(
        out.text,
        "openai/image: HTTP 400: rejected by the safety system"
    );
}

#[tokio::test]
async fn a_file_made_while_waiting_is_not_replaced() {
    let (f, fake) = openai(FakeImages::new(vec![answer(vec![png(8)])]));
    let call = f.ready("generate_image", json!({"prompt": "x", "path": "a.png"}));
    f.write("a.png", "made meanwhile");
    let out = call.run(&f.env, CancellationToken::new()).await;
    assert!(
        out.text.contains("created while waiting for permission"),
        "{}",
        out.text
    );
    assert_eq!(f.read("a.png"), "made meanwhile");
    assert!(lock(&fake.asked).is_empty(), "no image is paid for");
}

#[tokio::test]
async fn cancelling_stops_the_request() {
    let (f, _) = openai(FakeImages::hanging());
    let call = f.ready("generate_image", json!({"prompt": "x", "path": "a.png"}));
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        stop.cancel();
    });
    let out = call.run(&f.env, cancel).await;
    assert_eq!(out.text, "cancelled by the user");
    assert!(!f.root().join("a.png").exists());
}

#[tokio::test]
async fn reference_images_are_read_like_read_file_and_sent() {
    let (f, fake) = openai(FakeImages::new(vec![answer(vec![png(8)])]));
    f.write("ref/a.png", fixtures::png(4, 4));
    f.write("ref/m.png", fixtures::png(4, 4));
    let call = f.ready(
        "generate_image",
        json!({"prompt": "make it red", "path": "b.png", "images": ["ref/a.png"], "mask": "ref/m.png"}),
    );
    let Details::GenerateImage {
        references, mask, ..
    } = &call.details
    else {
        panic!();
    };
    assert_eq!(references[0].resolved, "ref/a.png");
    assert_eq!(mask.as_ref().unwrap().resolved, "ref/m.png");
    let out = call.run(&f.env, CancellationToken::new()).await;
    assert!(!out.is_error, "{}", out.text);
    let asked = lock(&fake.asked);
    assert_eq!(asked[0].references[0].bytes, fixtures::png(4, 4));
    assert!(asked[0].mask.is_some());
    drop(asked);

    // Denied for reading, not an image, not a regular file, a mask that
    // is not a PNG, outside the workspace.
    f.write(".env.png", fixtures::png(4, 4));
    let e = f.denied(
        "generate_image",
        json!({"prompt": "x", "path": "c.png", "images": [".env.png"]}),
    );
    assert!(e.contains(".env"), "{e}");
    f.write("notes.txt", "text");
    let e = f.failed(
        "generate_image",
        json!({"prompt": "x", "path": "c.png", "images": ["notes.txt"]}),
    );
    assert!(e.contains("not a PNG, JPEG or WebP image"), "{e}");
    symlink("/dev/zero", f.root().join("zero.png")).unwrap();
    let e = f.denied(
        "generate_image",
        json!({"prompt": "x", "path": "c.png", "images": ["zero.png"]}),
    );
    assert!(e.contains("outside"), "{e}");
    f.write("ref/j.jpg", fixtures::jpeg(4, 4));
    let e = f.failed(
        "generate_image",
        json!({"prompt": "x", "path": "c.png", "images": ["ref/a.png"], "mask": "ref/j.jpg"}),
    );
    assert!(e.contains("the mask must be a PNG"), "{e}");
    // A reference that asks makes the call ask.
    f.write("notes/r.png", fixtures::png(4, 4));
    let (g, _) = with_images(
        &format!("{CONFIG}\n[permissions.allow]\ngenerate_image = [\"**\"]\n"),
        Api::OpenAiCompatible,
        FakeImages::default(),
    );
    g.write("notes/r.png", fixtures::png(4, 4));
    let call = g.ready(
        "generate_image",
        json!({"prompt": "x", "path": "c.png", "images": ["notes/r.png"]}),
    );
    assert_eq!(call.action(), Action::Ask);
}

/// `/image-gen` (RFC 0047): no question, but the boundary and `deny`
/// rules hold.
#[tokio::test]
async fn for_the_user_it_asks_nothing_but_keeps_the_rules() {
    let (f, fake) = openai(FakeImages::new(vec![answer(vec![png(16)])]));
    let out = super::super::generate_image::for_user(&f.env, "art/a.png", "a red plane").await;
    assert!(!out.is_error, "{}", out.full);
    assert!(
        out.full.starts_with("created art/a.png (PNG 16×16"),
        "{}",
        out.full
    );
    assert!(f.root().join("art/a.png").is_file());
    assert_eq!(out.made.unwrap().images, 1);
    assert_eq!(lock(&fake.asked)[0].prompt, "a red plane");
    for path in [".git/a.png", "/tmp/x.png"] {
        let out = super::super::generate_image::for_user(&f.env, path, "x").await;
        assert!(out.is_error, "{path}");
        assert!(out.made.is_none());
    }
    assert_eq!(
        lock(&fake.asked).len(),
        1,
        "nothing is paid for a refused path"
    );
}
