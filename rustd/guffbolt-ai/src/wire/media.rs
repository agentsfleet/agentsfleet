//! Provider-neutral [`Media`] mapped onto `rig-core`'s canonical content
//! parts, capability checks against `rig-core`'s [`ReplayTarget`], and the
//! deterministic not-sent line when a wire or model cannot carry a part.

use base64::prelude::{BASE64_STANDARD, Engine as _};
use rig_core::completion::{Media as RigMedia, Place, ReplayTarget};
use rig_core::message::{
    Audio, AudioMediaType, DocumentContent, DocumentData, DocumentMediaType, DocumentSourceKind,
    Image, ImageMediaType, UserContent, Video, VideoMediaType,
};

use crate::{Inputs, Kind, Media, MediaType};

/// Base64 payload used in capability probes against `rig-core`'s `encodes`.
pub(crate) const PROBE_BASE64: &str = "AA==";

/// One [`Media`] encoded into its `rig-core` canonical payload.
pub(crate) enum Encoded {
    Image(Image),
    Document(DocumentContent),
    Audio(Audio),
    Video(Video),
}

impl Encoded {
    /// Encodes `media` once into its matching `rig-core` base64 payload.
    pub(crate) fn from_media(media: &Media) -> Self {
        Self::with_data(
            media.media_type,
            DocumentSourceKind::Base64(BASE64_STANDARD.encode(&media.data)),
        )
    }

    /// Lightweight probe payload carrying [`PROBE_BASE64`] instead of encoding
    /// potentially multi-megabyte media bytes before wire support is checked.
    pub(crate) fn probe(media_type: MediaType) -> Self {
        Self::with_data(
            media_type,
            DocumentSourceKind::Base64(PROBE_BASE64.to_owned()),
        )
    }

    fn with_data(media_type: MediaType, data: DocumentSourceKind) -> Self {
        match media_type {
            MediaType::Png => Self::image(data, ImageMediaType::PNG),
            MediaType::Jpeg => Self::image(data, ImageMediaType::JPEG),
            MediaType::Gif => Self::image(data, ImageMediaType::GIF),
            MediaType::Webp => Self::image(data, ImageMediaType::WEBP),
            MediaType::Pdf => Self::Document(DocumentContent {
                data: DocumentData::File(data),
                media_type: Some(DocumentMediaType::PDF),
                additional_params: None,
            }),
            MediaType::Wav => Self::audio(data, AudioMediaType::WAV),
            MediaType::Mp3 => Self::audio(data, AudioMediaType::MP3),
            MediaType::Aiff => Self::audio(data, AudioMediaType::AIFF),
            MediaType::Aac => Self::audio(data, AudioMediaType::AAC),
            MediaType::Ogg => Self::audio(data, AudioMediaType::OGG),
            MediaType::Flac => Self::audio(data, AudioMediaType::FLAC),
            MediaType::Mp4Audio => Self::audio(data, AudioMediaType::M4A),
            MediaType::Mp4 => Self::video(data, VideoMediaType::MP4),
            MediaType::Mpeg => Self::video(data, VideoMediaType::MPEG),
            MediaType::QuickTime => Self::video(data, VideoMediaType::MOV),
            MediaType::Webm => Self::video(data, VideoMediaType::WEBM),
            MediaType::Avi => Self::video(data, VideoMediaType::AVI),
        }
    }

    fn image(data: DocumentSourceKind, media_type: ImageMediaType) -> Self {
        Self::Image(Image {
            data,
            media_type: Some(media_type),
            ..Image::default()
        })
    }

    const fn audio(data: DocumentSourceKind, media_type: AudioMediaType) -> Self {
        Self::Audio(Audio {
            data,
            media_type: Some(media_type),
        })
    }

    const fn video(data: DocumentSourceKind, media_type: VideoMediaType) -> Self {
        Self::Video(Video {
            data,
            media_type: Some(media_type),
            additional_params: None,
        })
    }

    /// Borrows this payload for a `rig-core` `ReplayTarget::encodes` query.
    pub(crate) const fn as_rig_media(&self, place: Place) -> RigMedia<'_> {
        match self {
            Self::Image(image) => RigMedia::Image(image, place),
            Self::Document(document) => RigMedia::Document(document),
            Self::Audio(audio) => RigMedia::Audio(audio),
            Self::Video(video) => RigMedia::Video(video),
        }
    }

    /// Converts into a user-turn `rig-core` content block.
    pub(crate) fn into_user_content(self) -> UserContent {
        match self {
            Self::Image(image) => UserContent::Image(image),
            Self::Document(document) => UserContent::Document(document),
            Self::Audio(audio) => UserContent::Audio(audio),
            Self::Video(video) => UserContent::Video(video),
        }
    }
}

fn image_media_type(media_type: MediaType) -> Option<ImageMediaType> {
    match media_type {
        MediaType::Png => Some(ImageMediaType::PNG),
        MediaType::Jpeg => Some(ImageMediaType::JPEG),
        MediaType::Gif => Some(ImageMediaType::GIF),
        MediaType::Webp => Some(ImageMediaType::WEBP),
        _ => None,
    }
}

/// Extracts an image payload for a tool result; non-image media returns `None`
/// because `rig-core` tool results carry only text and pictures.
pub(crate) fn tool_image(media: &Media) -> Option<Image> {
    let media_type = image_media_type(media.media_type)?;
    Some(Image {
        data: DocumentSourceKind::Base64(BASE64_STANDARD.encode(&media.data)),
        media_type: Some(media_type),
        ..Image::default()
    })
}

/// Lightweight image probe for tool-result capability checks before base64 encoding.
pub(crate) fn probe_tool_image(media: &Media) -> Option<Image> {
    let media_type = image_media_type(media.media_type)?;
    Some(Image {
        data: DocumentSourceKind::Base64(PROBE_BASE64.to_owned()),
        media_type: Some(media_type),
        ..Image::default()
    })
}

/// Replaces a probe image's placeholder data with the base64-encoded bytes of `media`.
pub(crate) fn fill_image(image: &mut Image, media: &Media) {
    image.data = DocumentSourceKind::Base64(BASE64_STANDARD.encode(&media.data));
}

/// Deterministic not-sent text line substituted when a connection or model
/// cannot carry `media`.
pub(crate) fn not_sent(media: &Media) -> String {
    let kind = media.kind().as_str();
    let named = media
        .name
        .as_deref()
        .map_or_else(String::new, |name| format!(" \"{name}\""));
    format!("[{kind}{named} not sent: this request cannot carry {kind}]")
}

/// Computes the [`Inputs`] a `rig-core` [`ReplayTarget`] can carry for `model`.
pub(crate) fn replay_inputs(target: &dyn ReplayTarget, model: &str) -> Inputs {
    let mut inputs = Inputs::TEXT;
    let image = Image {
        data: DocumentSourceKind::Base64(PROBE_BASE64.to_owned()),
        media_type: Some(ImageMediaType::PNG),
        ..Image::default()
    };
    if target.accepts(model).user_images
        && target.encodes(model, RigMedia::Image(&image, Place::User))
    {
        inputs = inputs.with(Kind::Image);
    }
    let pdf = DocumentContent {
        data: DocumentData::File(DocumentSourceKind::Base64(PROBE_BASE64.to_owned())),
        media_type: Some(DocumentMediaType::PDF),
        additional_params: None,
    };
    if target.encodes(model, RigMedia::Document(&pdf)) {
        inputs = inputs.with(Kind::Pdf);
    }
    let audio = Audio {
        data: DocumentSourceKind::Base64(PROBE_BASE64.to_owned()),
        media_type: Some(AudioMediaType::WAV),
    };
    if target.encodes(model, RigMedia::Audio(&audio)) {
        inputs = inputs.with(Kind::Audio);
    }
    let video = Video {
        data: DocumentSourceKind::Base64(PROBE_BASE64.to_owned()),
        media_type: Some(VideoMediaType::MP4),
        additional_params: None,
    };
    if target.encodes(model, RigMedia::Video(&video)) {
        inputs = inputs.with(Kind::Video);
    }
    inputs
}

/// Whether `target` encodes a user-message media payload for `model`.
pub(crate) fn replay_encodes_user(
    target: &dyn ReplayTarget,
    model: &str,
    encoded: &Encoded,
) -> bool {
    if matches!(encoded, Encoded::Image(_)) && !target.accepts(model).user_images {
        return false;
    }
    target.encodes(model, encoded.as_rig_media(Place::User))
}

/// Whether `target` encodes a tool-result picture for `model` (either inline
/// in the tool result or moved by `rig-core`'s history adapter into the next
/// user message).
pub(crate) fn replay_encodes_tool_image(
    target: &dyn ReplayTarget,
    model: &str,
    image: &Image,
) -> bool {
    let accepts = target.accepts(model);
    if !accepts.user_images {
        return false;
    }
    let place = if accepts.tool_result_images {
        Place::ToolResult
    } else {
        Place::User
    };
    target.encodes(model, RigMedia::Image(image, place))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_tool_image_maps_all_image_types_and_skips_non_images() {
        for media_type in [
            MediaType::Png,
            MediaType::Jpeg,
            MediaType::Gif,
            MediaType::Webp,
        ] {
            let media = Media {
                media_type,
                data: vec![1, 2, 3].into(),
                name: None,
            };
            assert!(probe_tool_image(&media).is_some());
            assert!(tool_image(&media).is_some());
        }
        let pdf = Media {
            media_type: MediaType::Pdf,
            data: vec![1].into(),
            name: None,
        };
        assert!(probe_tool_image(&pdf).is_none());
        assert!(tool_image(&pdf).is_none());
    }
}
