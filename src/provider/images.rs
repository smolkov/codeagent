//! Image models (RFC 0047): one request that makes images from a prompt,
//! optionally from reference images, for `openai-compatible` and `gemini`.
//! The answer's bytes are checked before anyone writes them.

use std::sync::Arc;
use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use tokio::sync::OnceCell;
use tokio_util::sync::CancellationToken;

use super::error::{ErrorKind, ProviderError};
use super::gemini::Gemini;
use super::http::{Http, PostError};
use super::openai::OpenAi;
use super::remote::{Codec, RetryPolicy, cached_key};
use crate::config::{self, Api, ApiKey, KeySource};
use crate::image::{self, Kind};

/// The largest image an image model may send, in bytes.
pub const MAX_IMAGE: usize = 20 << 20;
/// Images in one call.
pub const MAX_COUNT: u32 = 4;
/// Reference images in one call.
pub const MAX_REFERENCES: usize = 4;
/// Characters of a prompt.
pub const MAX_PROMPT: usize = 4000;
/// The whole call, retries included.
pub const TIMEOUT: Duration = Duration::from_secs(120);

/// The sizes the tool offers; each adapter maps them to what its API takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    Square,
    Landscape,
    Portrait,
}

impl Size {
    pub fn parse(text: &str) -> Option<Size> {
        match text {
            "1024x1024" => Some(Size::Square),
            "1536x1024" => Some(Size::Landscape),
            "1024x1536" => Some(Size::Portrait),
            _ => None,
        }
    }

    pub fn text(self) -> &'static str {
        match self {
            Size::Square => "1024x1024",
            Size::Landscape => "1536x1024",
            Size::Portrait => "1024x1536",
        }
    }

    /// Gemini's `aspectRatio`.
    fn aspect(self) -> &'static str {
        match self {
            Size::Square => "1:1",
            Size::Landscape => "3:2",
            Size::Portrait => "2:3",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Background {
    Transparent,
    Opaque,
}

impl Background {
    pub fn parse(text: &str) -> Option<Background> {
        match text {
            "transparent" => Some(Background::Transparent),
            "opaque" => Some(Background::Opaque),
            _ => None,
        }
    }

    pub fn text(self) -> &'static str {
        match self {
            Background::Transparent => "transparent",
            Background::Opaque => "opaque",
        }
    }
}

/// A file read for the request: a reference image or a mask.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    pub kind: Kind,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageRequest {
    pub prompt: String,
    pub size: Size,
    pub count: u32,
    pub background: Option<Background>,
    /// The type asked for: PNG, JPEG or WebP.
    pub format: Kind,
    /// Reference images: with them the call edits (RFC 0047).
    pub references: Vec<Input>,
    /// Where to draw, as a PNG with transparency; `openai-compatible` only.
    pub mask: Option<Input>,
}

/// One image of the answer, checked: its type from the first bytes, its
/// size from the header, at most [`MAX_IMAGE`] bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Generated {
    pub kind: Kind,
    pub width: u32,
    pub height: u32,
    pub bytes: Vec<u8>,
}

impl Generated {
    /// Checks `bytes`; the error is for the model.
    pub fn check(bytes: Vec<u8>) -> Result<Generated, ProviderError> {
        if bytes.len() > MAX_IMAGE {
            return Err(ProviderError::protocol(format!(
                "the provider sent an image of {}, more than {}",
                image::size_text(bytes.len() as u64),
                image::size_text(MAX_IMAGE as u64)
            )));
        }
        let kind = Kind::sniff(&bytes)
            .filter(|k| matches!(k, Kind::Png | Kind::Jpeg | Kind::Webp))
            .ok_or_else(|| {
                ProviderError::protocol("the provider sent something that is not an image")
            })?;
        let (width, height) = image::dimensions(kind, &bytes)
            .filter(|&(w, h)| w > 0 && h > 0)
            .ok_or_else(|| {
                ProviderError::protocol(format!(
                    "the provider sent a {} image whose size cannot be read",
                    kind.name()
                ))
            })?;
        Ok(Generated {
            kind,
            width,
            height,
            bytes,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImageAnswer {
    pub images: Vec<Generated>,
    /// Tokens, when the API counts them.
    pub input_tokens: u64,
    pub output_tokens: u64,
}

pub trait ImageProvider: Send + Sync {
    /// Makes the images of `request`. Cancelling `cancel` ends the request.
    fn generate<'a>(
        &'a self,
        request: &'a ImageRequest,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, Result<ImageAnswer, ProviderError>>;
}

/// The image provider of a configured image model.
pub fn from_config(
    provider: &config::Provider,
    model: &config::Model,
    env: &crate::startup::Startup,
) -> Result<Arc<dyn ImageProvider>, ProviderError> {
    with_retry_base(provider, model, env, super::RETRY_BASE)
}

pub(crate) fn with_retry_base(
    provider: &config::Provider,
    model: &config::Model,
    env: &crate::startup::Startup,
    base: Duration,
) -> Result<Arc<dyn ImageProvider>, ProviderError> {
    if provider.api == Api::Anthropic {
        return Err(ProviderError::new(
            ErrorKind::Unsupported,
            "the anthropic API makes no images",
        ));
    }
    Ok(Arc::new(Remote {
        name: provider.name.clone(),
        api: provider.api,
        model: model.id.clone(),
        http: Http::new(provider.timeout)?,
        base_url: provider.base_url.trim_end_matches('/').to_owned(),
        key_source: provider.key.clone(),
        env: Arc::new(env.clone()),
        key: OnceCell::new(),
        retry: RetryPolicy {
            max_retries: provider.max_retries,
            base,
        },
    }))
}

struct Remote {
    name: String,
    api: Api,
    model: String,
    http: Http,
    base_url: String,
    key_source: KeySource,
    env: Arc<crate::startup::Startup>,
    key: OnceCell<Option<ApiKey>>,
    retry: RetryPolicy,
}

impl ImageProvider for Remote {
    fn generate<'a>(
        &'a self,
        request: &'a ImageRequest,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, Result<ImageAnswer, ProviderError>> {
        Box::pin(async move {
            tokio::select! {
                biased;
                () = cancel.cancelled() => Err(ProviderError::cancelled()),
                result = tokio::time::timeout(TIMEOUT, self.run(request)) => result.unwrap_or_else(|_| {
                    Err(ProviderError::new(
                        ErrorKind::Timeout,
                        format!("no image within {} s", TIMEOUT.as_secs()),
                    ))
                }),
            }
        })
    }
}

/// A body to post: its content type and bytes.
struct Body {
    content_type: String,
    bytes: Vec<u8>,
}

impl Body {
    fn json(value: &Value) -> Result<Body, ProviderError> {
        Ok(Body {
            content_type: "application/json".to_owned(),
            bytes: serde_json::to_vec(value)
                .map_err(|e| ProviderError::new(ErrorKind::InvalidRequest, e.to_string()))?,
        })
    }
}

impl Remote {
    async fn run(&self, request: &ImageRequest) -> Result<ImageAnswer, ProviderError> {
        let key = cached_key(&self.key, &self.name, &self.key_source, &self.env).await?;
        match self.api {
            Api::OpenAiCompatible => self.openai(request, key.as_ref()).await,
            Api::Gemini => self.gemini(request, key.as_ref()).await,
            Api::Anthropic => Err(ProviderError::new(
                ErrorKind::Unsupported,
                "the anthropic API makes no images",
            )),
        }
    }

    async fn openai(
        &self,
        request: &ImageRequest,
        key: Option<&ApiKey>,
    ) -> Result<ImageAnswer, ProviderError> {
        let (path, body) = if request.references.is_empty() {
            (
                "generations",
                Body::json(&openai_generation(&self.model, request))?,
            )
        } else {
            ("edits", openai_edit(&self.model, request))
        };
        let url = format!("{}/images/{path}", self.base_url);
        let headers = OpenAi.headers(key);
        let answer = self
            .post(
                &url,
                &headers,
                &body,
                |e| OpenAi.status_error(e),
                request.count,
            )
            .await?;
        let mut out = openai_answer(&answer)?;
        for item in answer_items(&answer) {
            if let Some(url) = item.get("url").and_then(Value::as_str) {
                self.check_image_url(url)?;
                let bytes = self.http.get(url, MAX_IMAGE.saturating_add(1)).await?;
                out.images.push(Generated::check(bytes)?);
            }
        }
        if out.images.is_empty() {
            return Err(ProviderError::protocol("the answer holds no image"));
        }
        Ok(out)
    }

    /// An image URL in an answer: HTTPS, or the host of `base_url` (a local
    /// server). The key is not sent with it, and redirects are not followed.
    fn check_image_url(&self, text: &str) -> Result<(), ProviderError> {
        let url = url::Url::parse(text)
            .map_err(|_| ProviderError::protocol("the answer has an invalid image URL"))?;
        let base_host = url::Url::parse(&self.base_url)
            .ok()
            .and_then(|b| b.host_str().map(str::to_owned));
        let ok = url.scheme() == "https"
            || (url.scheme() == "http" && url.host_str().map(str::to_owned) == base_host);
        if ok && url.username().is_empty() && url.password().is_none() {
            Ok(())
        } else {
            Err(ProviderError::protocol(
                "the answer's image URL is neither HTTPS nor on the provider's host",
            ))
        }
    }

    /// One request per image: the API makes one at a time.
    async fn gemini(
        &self,
        request: &ImageRequest,
        key: Option<&ApiKey>,
    ) -> Result<ImageAnswer, ProviderError> {
        let url = format!(
            "{}/v1beta/models/{}:generateContent",
            self.base_url, self.model
        );
        let headers = Gemini.headers(key);
        let body = Body::json(&gemini_body(request))?;
        let mut out = ImageAnswer::default();
        for _ in 0..request.count {
            let answer = self
                .post(&url, &headers, &body, |e| Gemini.status_error(e), 1)
                .await?;
            let one = gemini_answer(&answer)?;
            out.images.extend(one.images);
            out.input_tokens += one.input_tokens;
            out.output_tokens += one.output_tokens;
        }
        Ok(out)
    }

    /// Posts `body` and returns the JSON answer. Only a busy provider is
    /// tried again: a broken connection may have made, and billed, the
    /// images already.
    async fn post(
        &self,
        url: &str,
        headers: &[(&'static str, String)],
        body: &Body,
        status_error: impl Fn(super::http::StatusError) -> ProviderError,
        count: u32,
    ) -> Result<Value, ProviderError> {
        // Base64 is a third larger; some room for the rest of the JSON.
        let limit = (MAX_IMAGE / 3 * 4 + (1 << 20)).saturating_mul(count.max(1) as usize);
        let mut attempt = 0;
        loop {
            let result = self
                .http
                .post_typed(url, headers, &body.content_type, body.bytes.clone())
                .await;
            let error = match result {
                Ok(mut response) => {
                    let bytes = self.http.body(&mut response, limit).await?;
                    return serde_json::from_slice(&bytes)
                        .map_err(|e| ProviderError::protocol(format!("invalid JSON answer: {e}")));
                }
                Err(PostError::Provider(e)) => e,
                Err(PostError::Status(status)) => status_error(status),
            };
            let busy = matches!(error.kind, ErrorKind::RateLimit | ErrorKind::Overloaded);
            if !busy || attempt >= self.retry.max_retries {
                return Err(error);
            }
            let wait = self.retry.delay(attempt, error.kind, error.retry_after);
            tracing::info!(provider = %self.name, error = %error, "retrying the image request");
            tokio::time::sleep(wait).await;
            attempt += 1;
        }
    }
}

fn answer_items(answer: &Value) -> &[Value] {
    answer
        .get("data")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// `POST /images/generations`.
fn openai_generation(model: &str, request: &ImageRequest) -> Value {
    let mut body = json!({
        "model": model,
        "prompt": request.prompt,
        "n": request.count,
        "size": request.size.text(),
    });
    if let Some(object) = body.as_object_mut() {
        for (key, value) in openai_options(request) {
            object.insert(key.to_owned(), json!(value));
        }
    }
    body
}

/// Options sent only when they differ from the APIs' defaults, so that
/// servers that do not know them still work.
fn openai_options(request: &ImageRequest) -> Vec<(&'static str, &'static str)> {
    let mut out = Vec::new();
    if let Some(background) = request.background {
        out.push(("background", background.text()));
    }
    match request.format {
        Kind::Jpeg => out.push(("output_format", "jpeg")),
        Kind::Webp => out.push(("output_format", "webp")),
        _ => {}
    }
    out
}

/// `POST /images/edits`, as `multipart/form-data`.
fn openai_edit(model: &str, request: &ImageRequest) -> Body {
    let mut fields: Vec<(&str, String)> = vec![
        ("model", model.to_owned()),
        ("prompt", request.prompt.clone()),
        ("n", request.count.to_string()),
        ("size", request.size.text().to_owned()),
    ];
    for (key, value) in openai_options(request) {
        fields.push((key, value.to_owned()));
    }
    let name = if request.references.len() > 1 {
        "image[]"
    } else {
        "image"
    };
    let mut files: Vec<(&str, String, &Input)> = request
        .references
        .iter()
        .enumerate()
        .map(|(i, input)| {
            (
                name,
                format!("image-{}.{}", i + 1, input.kind.extension()),
                input,
            )
        })
        .collect();
    if let Some(mask) = &request.mask {
        files.push(("mask", "mask.png".to_owned(), mask));
    }
    multipart(&fields, &files)
}

/// A `multipart/form-data` body with a boundary that occurs in no part.
fn multipart(fields: &[(&str, String)], files: &[(&str, String, &Input)]) -> Body {
    let contains = |boundary: &str| {
        let b = boundary.as_bytes();
        fields.iter().any(|(_, v)| v.contains(boundary))
            || files
                .iter()
                .any(|(_, _, f)| f.bytes.windows(b.len()).any(|w| w == b))
    };
    let mut seed: Vec<u8> = fields.iter().flat_map(|(_, v)| v.bytes()).collect();
    let mut boundary = String::new();
    for round in 0u32..16 {
        seed.extend_from_slice(&round.to_le_bytes());
        let hash = image::hex(&image::sha256(&seed));
        boundary = format!("codeagent-{}", hash.get(..32).unwrap_or(&hash));
        if !contains(&boundary) {
            break;
        }
    }
    let mut bytes = Vec::new();
    for (name, value) in fields {
        bytes.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n")
                .as_bytes(),
        );
        bytes.extend_from_slice(value.as_bytes());
        bytes.extend_from_slice(b"\r\n");
    }
    for (name, file_name, input) in files {
        bytes.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"; filename=\"{file_name}\"\r\nContent-Type: {}\r\n\r\n",
                input.kind.media_type()
            )
            .as_bytes(),
        );
        bytes.extend_from_slice(&input.bytes);
        bytes.extend_from_slice(b"\r\n");
    }
    bytes.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    Body {
        content_type: format!("multipart/form-data; boundary={boundary}"),
        bytes,
    }
}

/// The images in base64 and the tokens of an OpenAI answer; images given
/// as URLs are fetched by the caller.
fn openai_answer(answer: &Value) -> Result<ImageAnswer, ProviderError> {
    let mut out = ImageAnswer::default();
    for item in answer_items(answer) {
        if let Some(data) = item.get("b64_json").and_then(Value::as_str) {
            let bytes = image::base64_decode(data)
                .ok_or_else(|| ProviderError::protocol("the answer holds invalid base64"))?;
            out.images.push(Generated::check(bytes)?);
        }
    }
    let usage = answer.get("usage");
    let count = |key: &str| {
        usage
            .and_then(|u| u.get(key))
            .and_then(Value::as_u64)
            .unwrap_or(0)
    };
    out.input_tokens = count("input_tokens");
    out.output_tokens = count("output_tokens");
    Ok(out)
}

/// `generateContent` with the reference images first, then the prompt.
fn gemini_body(request: &ImageRequest) -> Value {
    let mut parts: Vec<Value> = request
        .references
        .iter()
        .map(|input| {
            json!({"inlineData": {
                "mimeType": input.kind.media_type(),
                "data": image::base64(&input.bytes),
            }})
        })
        .collect();
    parts.push(json!({"text": request.prompt}));
    json!({
        "contents": [{"role": "user", "parts": parts}],
        "generationConfig": {
            "responseModalities": ["IMAGE"],
            "imageConfig": {"aspectRatio": request.size.aspect()},
        },
    })
}

/// The images of a Gemini answer; none is a refusal, with the reason the
/// answer gives.
fn gemini_answer(answer: &Value) -> Result<ImageAnswer, ProviderError> {
    let mut out = ImageAnswer::default();
    let mut texts = Vec::new();
    let candidate = answer.pointer("/candidates/0");
    let parts = candidate
        .and_then(|c| c.pointer("/content/parts"))
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    for part in parts {
        if let Some(data) = part.pointer("/inlineData/data").and_then(Value::as_str) {
            let bytes = image::base64_decode(data)
                .ok_or_else(|| ProviderError::protocol("the answer holds invalid base64"))?;
            out.images.push(Generated::check(bytes)?);
        } else if let Some(text) = part.get("text").and_then(Value::as_str) {
            texts.push(text.trim().to_owned());
        }
    }
    if out.images.is_empty() {
        let reason = answer
            .pointer("/promptFeedback/blockReason")
            .or_else(|| candidate.and_then(|c| c.get("finishReason")))
            .and_then(Value::as_str)
            .unwrap_or("no image in the answer");
        let mut message = format!("the provider made no image: {reason}");
        let said: Vec<&String> = texts.iter().filter(|t| !t.is_empty()).collect();
        if !said.is_empty() {
            message.push_str(": ");
            message.push_str(
                &said
                    .iter()
                    .map(|t| t.as_str())
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        }
        return Err(ProviderError::new(ErrorKind::InvalidRequest, message));
    }
    let count = |key: &str| {
        answer
            .pointer(&format!("/usageMetadata/{key}"))
            .and_then(Value::as_u64)
            .unwrap_or(0)
    };
    out.input_tokens = count("promptTokenCount");
    out.output_tokens = count("candidatesTokenCount");
    Ok(out)
}

/// An image provider for tests: answers from a list, and records what it
/// was asked.
#[cfg(test)]
pub mod fake {
    use std::sync::Mutex;

    use super::*;
    use crate::sync::lock;

    #[derive(Default)]
    pub struct FakeImages {
        answers: Mutex<Vec<Result<ImageAnswer, ProviderError>>>,
        pub asked: Mutex<Vec<ImageRequest>>,
        /// Wait for the cancel token instead of answering.
        pub hang: bool,
    }

    impl FakeImages {
        pub fn new(answers: Vec<Result<ImageAnswer, ProviderError>>) -> FakeImages {
            FakeImages {
                answers: Mutex::new(answers),
                ..FakeImages::default()
            }
        }

        pub fn hanging() -> FakeImages {
            FakeImages {
                hang: true,
                ..FakeImages::default()
            }
        }
    }

    impl ImageProvider for FakeImages {
        fn generate<'a>(
            &'a self,
            request: &'a ImageRequest,
            cancel: CancellationToken,
        ) -> BoxFuture<'a, Result<ImageAnswer, ProviderError>> {
            Box::pin(async move {
                lock(&self.asked).push(request.clone());
                if self.hang {
                    cancel.cancelled().await;
                    return Err(ProviderError::cancelled());
                }
                let mut answers = lock(&self.answers);
                if answers.is_empty() {
                    return Err(ProviderError::protocol("no more fake answers"));
                }
                answers.remove(0)
            })
        }
    }
}

#[cfg(test)]
mod tests;
