//! `generate_image` (RFC 0047): an image from a prompt, made by the image
//! model of `[tools] image_model`, written as files. With reference images
//! it edits them. It asks by default: each image costs money.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::config::{Action, Api, Tool};
use crate::image::{self, Kind};
use crate::permissions::{Decision, Resolved, path_proposals};
use crate::provider::ToolSpec;
use crate::provider::images::{
    Background, Generated, ImageProvider, ImageRequest, Input, MAX_COUNT, MAX_IMAGE, MAX_PROMPT,
    MAX_REFERENCES, Size,
};

use super::output::{ImagesMade, ToolOutput};
use super::question::{Details, PathDetails, Text};
use super::text::write_atomic;
use super::{Call, Env, Failure, Op as AnyOp};

pub const NAME: &str = "generate_image";

/// The image model of a session.
pub struct ImageEnv {
    pub provider: Arc<dyn ImageProvider>,
    /// `provider/model`.
    pub model: String,
    pub api: Api,
}

impl fmt::Debug for ImageEnv {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImageEnv")
            .field("model", &self.model)
            .field("api", &self.api)
            .finish_non_exhaustive()
    }
}

impl ImageEnv {
    /// The image model of `[tools] image_model`; `None` without one, or
    /// when its provider cannot be made (logged).
    pub fn from_config(
        config: &crate::config::Config,
        startup: &crate::startup::Startup,
    ) -> Option<Arc<ImageEnv>> {
        let model_ref = config.image_model.as_ref()?;
        let (provider, model) = config.image()?;
        match crate::provider::images::from_config(provider, model, startup) {
            Ok(images) => Some(Arc::new(ImageEnv {
                provider: images,
                model: model_ref.to_string(),
                api: provider.api,
            })),
            Err(e) => {
                tracing::warn!(model = %model_ref, error = %e, "image model not available");
                None
            }
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Args {
    prompt: String,
    path: String,
    size: Option<String>,
    count: Option<u32>,
    background: Option<String>,
    overwrite: Option<bool>,
    /// Reference images: the call edits them (RFC 0047).
    images: Option<Vec<String>>,
    mask: Option<String>,
}

#[derive(Debug)]
pub struct Op {
    request: ImageRequest,
    targets: Vec<Target>,
    references: Vec<Resolved>,
    mask: Option<Resolved>,
}

#[derive(Debug)]
struct Target {
    path: Resolved,
    /// The file existed when the user was asked (`overwrite`).
    existed: bool,
    dirs: Vec<PathBuf>,
}

/// The spec, offered only when an image model is configured.
pub fn spec() -> ToolSpec {
    ToolSpec {
        name: NAME.into(),
        description: "Make an image from a text prompt with the image model and save it as a \
             file (PNG, JPEG or WebP, by the extension): icons, placeholder pictures, \
             illustrations. With images, edit or combine those reference images instead. \
             Each image costs money; describe what you want precisely, and make one image \
             unless the user asks for more."
            .into(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "prompt": {"type": "string", "description": "What to draw: subject, style, colours, text in the image. At most 4000 characters."},
                "path": {"type": "string", "description": "File to write: .png (default), .jpg or .webp. With count above 1, -2, -3 … go before the extension of the further files."},
                "size": {"type": "string", "enum": ["1024x1024", "1536x1024", "1024x1536"], "description": "Default 1024x1024."},
                "count": {"type": "integer", "minimum": 1, "maximum": 4, "description": "Images to make. Default 1."},
                "background": {"type": "string", "enum": ["transparent", "opaque"], "description": "Where the model supports it. Default opaque."},
                "overwrite": {"type": "boolean", "description": "Allow replacing existing files. Default false."},
                "images": {"type": "array", "items": {"type": "string"}, "maxItems": 4, "description": "Reference images in the workspace (PNG, JPEG, WebP) to edit or combine."},
                "mask": {"type": "string", "description": "A PNG with transparent areas where the first reference image may change; openai-compatible image models only."}
            },
            "required": ["prompt", "path"],
            "additionalProperties": false
        }),
    }
}

pub(super) fn prepare(env: &Env, args: Result<Args, Failure>) -> Result<Call, Failure> {
    let args = args?;
    let Some(images) = env.images.as_deref() else {
        return Err("generate_image is not available: no [tools] image_model"
            .to_owned()
            .into());
    };
    let prompt = args.prompt.trim().to_owned();
    if prompt.is_empty() {
        return Err("prompt is empty".to_owned().into());
    }
    if prompt.chars().count() > MAX_PROMPT {
        return Err(format!("prompt is longer than {MAX_PROMPT} characters").into());
    }
    let size = match args.size.as_deref() {
        None => Size::Square,
        Some(text) => Size::parse(text)
            .ok_or_else(|| format!("size must be 1024x1024, 1536x1024 or 1024x1536, not {text}"))?,
    };
    let count = args.count.unwrap_or(1);
    if !(1..=MAX_COUNT).contains(&count) {
        return Err(format!("count must be 1–{MAX_COUNT}, not {count}").into());
    }
    let background = match args.background.as_deref() {
        None => None,
        Some(text) => Some(
            Background::parse(text)
                .ok_or_else(|| format!("background must be transparent or opaque, not {text}"))?,
        ),
    };
    let (path_text, format) = with_extension(&args.path)?;
    if images.api == Api::Gemini && format != Kind::Png {
        return Err("gemini image models make PNG images; use a .png path"
            .to_owned()
            .into());
    }
    if images.api == Api::Gemini && args.mask.is_some() {
        return Err("mask is for openai-compatible image models only"
            .to_owned()
            .into());
    }

    // The files to write, each checked like `write_file`.
    let overwrite = args.overwrite.unwrap_or(false);
    let mut decision: Option<Decision> = None;
    let mut targets = Vec::new();
    let mut shown_paths = Vec::new();
    for name in numbered(&path_text, count) {
        let path = env.workspace.resolve(&name);
        let d = env.checker().check_path(Tool::GenerateImage, &path);
        if d.action == Action::Deny {
            return Err(Failure::Denied(d.denial()));
        }
        let shown = path.display();
        let existed = match fs::metadata(&path.abs) {
            Ok(meta) if meta.is_dir() => return Err(format!("{shown} is a directory").into()),
            Ok(_) if !overwrite => {
                return Err(
                    format!("{shown} exists; choose another path, or set overwrite").into(),
                );
            }
            Ok(_) => true,
            Err(_) => false,
        };
        let dirs = missing_dirs(env, &path.abs)?;
        decision = Some(stricter(decision, d));
        shown_paths.push(PathDetails::new(&name, &path));
        targets.push(Target {
            path,
            existed,
            dirs,
        });
    }
    let mut decision = decision.ok_or_else(|| Failure::Error("no path".into()))?;

    // Reference images and the mask go to the image provider: each must
    // be readable without a question, like `read_file`.
    let mut references = Vec::new();
    let mut inputs = Vec::new();
    let refs = args.images.unwrap_or_default();
    if refs.len() > MAX_REFERENCES {
        return Err(format!("at most {MAX_REFERENCES} images").into());
    }
    for text in &refs {
        let (path, input, d) = read_input(env, text)?;
        decision = stricter(Some(decision), d);
        references.push(path);
        inputs.push(input);
    }
    let mask = match &args.mask {
        None => None,
        Some(_) if refs.is_empty() => {
            return Err("mask needs images: the reference image to edit"
                .to_owned()
                .into());
        }
        Some(text) => {
            let (path, input, d) = read_input(env, text)?;
            if input.kind != Kind::Png {
                return Err(format!("{}: the mask must be a PNG", path.display()).into());
            }
            decision = stricter(Some(decision), d);
            Some((path, input))
        }
    };

    let first = targets
        .first()
        .map(|t| t.path.clone())
        .ok_or_else(|| Failure::Error("no path".into()))?;
    let summary = match count {
        1 => format!("{} with {}", first.display(), images.model),
        n => format!(
            "{} (+{} more) with {}",
            first.display(),
            n - 1,
            images.model
        ),
    };
    let details = Details::GenerateImage {
        paths: shown_paths,
        prompt: Text::new(prompt.clone()),
        model: images.model.clone(),
        size: size.text().to_owned(),
        count,
        background: background.map(|b| b.text().to_owned()),
        format: format.name().to_owned(),
        references: refs
            .iter()
            .zip(&references)
            .map(|(t, r)| PathDetails::new(t, r))
            .collect(),
        mask: match (&args.mask, &mask) {
            (Some(t), Some((r, _))) => Some(PathDetails::new(t, r)),
            _ => None,
        },
        replaces: targets.iter().any(|t| t.existed),
    };
    let proposals = path_proposals(Tool::GenerateImage, &first);
    let (mask_path, mask_input) = match mask {
        Some((p, i)) => (Some(p), Some(i)),
        None => (None, None),
    };
    Ok(Call {
        summary,
        details,
        proposals,
        decision,
        denial: None,
        op: AnyOp::Image(Op {
            request: ImageRequest {
                prompt,
                size,
                count,
                background,
                format,
                references: inputs,
                mask: mask_input,
            },
            targets,
            references,
            mask: mask_path,
        }),
    })
}

/// The stricter of two decisions; the first wins a tie.
fn stricter(current: Option<Decision>, next: Decision) -> Decision {
    match current {
        Some(d) if d.action >= next.action => d,
        _ => next,
    }
}

/// The path with its extension and the type it asks for; no extension
/// is `.png`.
fn with_extension(text: &str) -> Result<(String, Kind), Failure> {
    let path = Path::new(text);
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase());
    match ext.as_deref() {
        None => Ok((format!("{text}.png"), Kind::Png)),
        Some("png") => Ok((text.to_owned(), Kind::Png)),
        Some("jpg" | "jpeg") => Ok((text.to_owned(), Kind::Jpeg)),
        Some("webp") => Ok((text.to_owned(), Kind::Webp)),
        Some(other) => Err(format!(
            "the extension .{other} is not an image type; use .png, .jpg or .webp"
        )
        .into()),
    }
}

/// `send.png`, `send-2.png`, `send-3.png` for `count` 3.
fn numbered(path: &str, count: u32) -> Vec<String> {
    let (stem, ext) = match path.rfind('.') {
        Some(dot) if !path.get(dot..).unwrap_or("").contains('/') => (
            path.get(..dot).unwrap_or(path),
            path.get(dot..).unwrap_or(""),
        ),
        _ => (path, ""),
    };
    (1..=count)
        .map(|n| match n {
            1 => path.to_owned(),
            n => format!("{stem}-{n}{ext}"),
        })
        .collect()
}

/// Parent directories to create; a parent that is a file is an error.
fn missing_dirs(env: &Env, path: &Path) -> Result<Vec<PathBuf>, Failure> {
    let mut dirs = Vec::new();
    let mut parent = path.parent();
    while let Some(dir) = parent {
        match fs::metadata(dir) {
            Ok(meta) if meta.is_dir() => break,
            Ok(_) => {
                let shown = env.workspace.locate(dir).display();
                return Err(format!("{shown} is a file, not a directory").into());
            }
            Err(_) => dirs.push(dir.to_path_buf()),
        }
        parent = dir.parent();
    }
    dirs.reverse();
    Ok(dirs)
}

/// A reference image or mask: checked with the `read_file` rules (a link
/// by where it points), a regular file of at most [`MAX_IMAGE`] bytes,
/// PNG, JPEG or WebP by its first bytes.
fn read_input(env: &Env, text: &str) -> Result<(Resolved, Input, Decision), Failure> {
    let path = env.workspace.resolve(text);
    let decision = env.checker().check_path(Tool::ReadFile, &path);
    if decision.action == Action::Deny {
        return Err(Failure::Denied(decision.denial()));
    }
    let shown = path.display();
    let bytes = crate::files::read_regular(&path.abs, MAX_IMAGE)
        .map_err(|e| Failure::Error(format!("{shown}: {e}")))?;
    if bytes.len() > MAX_IMAGE {
        return Err(format!(
            "{shown} is larger than {}",
            image::size_text(MAX_IMAGE as u64)
        )
        .into());
    }
    let kind = Kind::sniff(&bytes)
        .filter(|k| matches!(k, Kind::Png | Kind::Jpeg | Kind::Webp))
        .ok_or_else(|| format!("{shown} is not a PNG, JPEG or WebP image"))?;
    Ok((path, Input { kind, bytes }, decision))
}

impl Op {
    pub fn recheck(&self, env: &Env) -> Action {
        let checker = env.checker();
        self.targets
            .iter()
            .map(|t| checker.check_path(Tool::GenerateImage, &t.path).action)
            .chain(
                self.references
                    .iter()
                    .chain(&self.mask)
                    .map(|p| checker.check_path(Tool::ReadFile, p).action),
            )
            .max()
            .unwrap_or(Action::Deny)
    }

    pub async fn run(self, env: &Env, cancel: CancellationToken) -> ToolOutput {
        let Some(images) = env.images.clone() else {
            return ToolOutput::error("generate_image is not available: no [tools] image_model");
        };
        // A file made while the question was open is not replaced.
        for target in &self.targets {
            if !target.existed && fs::symlink_metadata(&target.path.abs).is_ok() {
                return ToolOutput::error(format!(
                    "{} was created while waiting for permission",
                    target.path.display()
                ));
            }
        }
        let answer = match images.provider.generate(&self.request, cancel).await {
            Ok(answer) => answer,
            Err(e) if e.kind == crate::provider::ErrorKind::Cancelled => {
                return super::cancelled("");
            }
            Err(e) => return ToolOutput::error(format!("{}: {e}", images.model)),
        };
        let made = ImagesMade {
            model: images.model.clone(),
            images: answer.images.len() as u64,
            input_tokens: answer.input_tokens,
            output_tokens: answer.output_tokens,
        };
        let mut output = self.write(&images.model, answer.images);
        output.made = Some(made);
        output
    }

    /// Writes the images to the targets, in order; nothing is written if an
    /// image is not of the type asked for.
    fn write(&self, model: &str, images: Vec<Generated>) -> ToolOutput {
        if let Some(wrong) = images.iter().find(|g| g.kind != self.request.format) {
            return ToolOutput::error(format!(
                "{model} made a {} image, not {}; nothing was written",
                wrong.kind.name(),
                self.request.format.name()
            ));
        }
        let mut lines = Vec::new();
        let mut shown_images = Vec::new();
        let made = images.len();
        for (target, generated) in self.targets.iter().zip(images) {
            let shown = target.path.display();
            for dir in &target.dirs {
                if let Err(e) = fs::create_dir_all(dir) {
                    return ToolOutput::error(format!("{}: {e}", dir.display()));
                }
            }
            if let Err(e) = write_atomic(&target.path.abs, &generated.bytes, None) {
                return ToolOutput::error(format!("{shown}: {e}"));
            }
            let verb = if target.existed {
                "replaced"
            } else {
                "created"
            };
            lines.push(format!(
                "{verb} {shown} ({} {}×{}, {}) with {model}",
                generated.kind.name(),
                generated.width,
                generated.height,
                image::size_text(generated.bytes.len() as u64)
            ));
            // The model may look at it, if it fits the limit of a message
            // image (RFC 0034).
            if let Ok(image) = image::Image::from_bytes(generated.bytes) {
                shown_images.push(image);
            }
        }
        if made < self.targets.len() {
            lines.push(format!(
                "{model} made {made} of {} images",
                self.targets.len()
            ));
        }
        let mut output = ToolOutput::ok(lines.join("\n"));
        output.images = shown_images;
        output
    }
}

/// `/image-gen PATH PROMPT` (RFC 0047): the user asked for this image, so
/// an `ask` is not a question; the workspace boundary and `deny` rules
/// still hold. The output, an error too; `made` counts what the image
/// model made even when writing failed.
pub async fn for_user(env: &Env, path: &str, prompt: &str) -> ToolOutput {
    let arguments = json!({"prompt": prompt, "path": path});
    let call = match super::prepare(env, NAME, &arguments) {
        super::Prepared::Ready(call) => call,
        super::Prepared::Denied(out) | super::Prepared::Failed(out) => return out,
    };
    if call.action() == Action::Deny {
        return ToolOutput::error(call.decision.denial());
    }
    call.run(env, CancellationToken::new()).await
}
