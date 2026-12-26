//! Non-secret inference settings persisted with a model and pinned on its run.

use std::borrow::Cow;

use garde::Validate;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

/// Largest provider-native model identity, in bytes: what one btree index row
/// holds.
///
/// The tighter of its two indexes is `model.tenant_models`' UNIQUE
/// (`tenant_id`, `workspace_id`, `model_name`, `secret_ref`). Postgres refuses
/// an index row past 2,704 bytes; less its 8-byte tuple header, the two 16-byte
/// `uuid`s, the name's 4-byte varlena header and a `secret_ref` at the vault's
/// 64-byte name bound with its 1-byte header, 2,595 remain. The catalogue's
/// UNIQUE (`provider`, `model_name`) holds more.
// limit: DB10
pub const MODEL_ID_MAX_BYTES: usize = 2704 - 8 - 16 - 16 - 4 - 65;

/// Static refusal marker when an `inference.inputs` entry is not a known kind.
pub const UNKNOWN_INPUT_KIND: &str =
    "inference.inputs entries must be one of text, image, pdf, audio, or video";

/// Validation marker when `inference.inputs` omits `text`.
pub const INPUTS_MISSING_TEXT: &str = "inference.inputs must include text";

/// Validation marker when `inference.inputs` repeats a kind.
pub const INPUTS_DUPLICATE: &str = "inference.inputs must not repeat a kind";

/// One input modality a model accepts directly on a request.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InputKind {
    /// Plain text.
    Text,
    /// Inline raster picture.
    Image,
    /// Inline Portable Document Format (PDF) document.
    Pdf,
    /// Inline audio clip.
    Audio,
    /// Inline video clip.
    Video,
}

impl InputKind {
    const fn bit(self) -> u8 {
        match self {
            Self::Text => 1 << 0,
            Self::Image => 1 << 1,
            Self::Pdf => 1 << 2,
            Self::Audio => 1 << 3,
            Self::Video => 1 << 4,
        }
    }
}

impl<'de> Deserialize<'de> for InputKind {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = Cow::<'de, str>::deserialize(deserializer)?;
        match text.as_ref() {
            "text" => Ok(Self::Text),
            "image" => Ok(Self::Image),
            "pdf" => Ok(Self::Pdf),
            "audio" => Ok(Self::Audio),
            "video" => Ok(Self::Video),
            _ => Err(D::Error::custom(UNKNOWN_INPUT_KIND)),
        }
    }
}

/// Default input kinds when saved model settings omit `inputs`: text and image.
#[must_use]
pub fn default_inputs() -> Vec<InputKind> {
    vec![InputKind::Text, InputKind::Image]
}

fn is_default_inputs(inputs: &[InputKind]) -> bool {
    inputs == [InputKind::Text, InputKind::Image]
}

fn validate_inputs<C>(inputs: &[InputKind], _context: &C) -> garde::Result {
    let mut seen = 0_u8;
    for kind in inputs {
        let bit = kind.bit();
        if seen & bit != 0 {
            return Err(garde::Error::new(INPUTS_DUPLICATE));
        }
        seen |= bit;
    }
    if seen & InputKind::Text.bit() == 0 {
        return Err(garde::Error::new(INPUTS_MISSING_TEXT));
    }
    Ok(())
}

/// The provider API rig uses for this configured model.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InferenceApi {
    /// OpenAI-compatible chat completions.
    Chat,
    /// `OpenAI` Responses.
    Responses,
    /// Anthropic Messages.
    Messages,
    /// Google's native `GenerateContent` API.
    Gemini,
    /// Ollama's native chat API.
    Ollama,
}

/// Admin-owned model settings; credentials remain separate vault references.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct ModelInference {
    /// Explicit provider API; never inferred from a model identifier.
    #[garde(skip)]
    pub api: InferenceApi,
    /// HTTPS provider base. Host safety is proven by the credential service.
    #[garde(length(chars, min = 1, max = af_validate::TEXT_MAX_CHARS))]
    pub base_url: String,
    /// Registered rig dialect, or absent for a plain compatible gateway. The
    /// native Gemini and Ollama APIs take none.
    #[garde(inner(length(chars, min = 1, max = af_validate::TEXT_MAX_CHARS)))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dialect: Option<String>,
    /// Model's configured maximum completion length, including reasoning.
    #[garde(range(min = 1))]
    pub max_output_tokens: u32,
    /// Longest prompt the provider takes, where it refuses one before the
    /// context window is full. Absent means the window alone bounds a prompt.
    #[garde(inner(range(min = 1)))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_input_tokens: Option<u32>,
    /// Input kinds this model reads directly; absent means text and image.
    #[garde(custom(validate_inputs))]
    #[serde(default = "default_inputs", skip_serializing_if = "is_default_inputs")]
    pub inputs: Vec<InputKind>,
}
