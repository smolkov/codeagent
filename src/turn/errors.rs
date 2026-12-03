//! The text of provider errors, and models that refuse images.

use crate::config::Model;
use crate::provider::{Block, ErrorKind, ProviderError};
use crate::tools;

/// Whether any of `messages` holds an image.
pub(super) fn has_images(messages: &[crate::provider::Message]) -> bool {
    messages
        .iter()
        .any(|m| m.content.iter().any(|b| matches!(b, Block::Image(_))))
}

/// Whether `e` is the API refusing the images of a request: a rejected
/// request whose message speaks of images (RFC 0034).
pub(super) fn refuses_images(e: &ProviderError) -> bool {
    matches!(e.kind, ErrorKind::InvalidRequest | ErrorKind::Unsupported)
        && e.message.to_lowercase().contains("image")
}

/// What follows the error of a model that refused an image.
pub(super) fn refused_images_hint(model_name: &str) -> String {
    let table = match model_name.split_once('/') {
        Some((provider, model)) => format!("[providers.{provider}.models.{model}]"),
        None => "its model table".to_owned(),
    };
    format!(
        "\n{model_name} refused the image; this session sends images to it as notes from now \
         on. If the model does not read images, set `images = false` in {table}."
    )
}

pub(super) fn error_message(model: &Model, model_name: &str, e: &ProviderError) -> String {
    match e.kind {
        // Retried already (see `spec/providers.md`, "Adapters").
        ErrorKind::RateLimit | ErrorKind::Overloaded => {
            let provider = model_name.split_once('/').map_or(model_name, |(p, _)| p);
            format!(
                "{}\nthe provider is busy; send the message again later, or raise max_retries \
                 in [providers.{provider}]",
                e.message
            )
        }
        ErrorKind::ContextTooLong => format!(
            "the conversation is too long for {} ({} tokens); start a new session",
            model.display_name,
            tools::group(usize::try_from(model.context_window).unwrap_or(usize::MAX))
        ),
        _ => e.message.clone(),
    }
}
