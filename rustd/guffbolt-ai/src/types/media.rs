//! Input kinds a model reads, media formats the wires carry, and the parts
//! a user message or tool result is built from.

use std::fmt;

use bytes::Bytes;
use serde::de::Error as _;
use serde::ser::SerializeSeq as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// One kind of input a model can read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Plain text, carried by every model.
    Text,
    /// A still picture.
    Image,
    /// A Portable Document Format file.
    Pdf,
    /// Spoken or recorded sound.
    Audio,
    /// Moving pictures, with or without sound.
    Video,
}

impl Kind {
    /// Every input kind in canonical wire order.
    pub const ALL: [Self; 5] = [Self::Text, Self::Image, Self::Pdf, Self::Audio, Self::Video];

    /// The kind's lowercase name on the wire and in not-sent lines.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Image => "image",
            Self::Pdf => "pdf",
            Self::Audio => "audio",
            Self::Video => "video",
        }
    }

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

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The set of [`Kind`]s a model or connection reads; always holds [`Kind::Text`].
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Inputs(u8);

impl Inputs {
    /// Text alone.
    pub const TEXT: Self = Self(Kind::Text.bit());
    /// Text and pictures: the default when a model omits `inputs`.
    pub const TEXT_AND_IMAGE: Self = Self(Kind::Text.bit() | Kind::Image.bit());
    /// All five kinds.
    pub const ALL: Self = Self(
        Kind::Text.bit()
            | Kind::Image.bit()
            | Kind::Pdf.bit()
            | Kind::Audio.bit()
            | Kind::Video.bit(),
    );

    /// Whether `kind` is in the set.
    #[must_use]
    pub const fn contains(self, kind: Kind) -> bool {
        self.0 & kind.bit() != 0
    }

    /// The same set with `kind` added.
    #[must_use]
    pub const fn with(self, kind: Kind) -> Self {
        Self(self.0 | kind.bit())
    }

    /// The kinds present in both sets; always keeps [`Kind::Text`].
    #[must_use]
    pub const fn intersect(self, other: Self) -> Self {
        Self((self.0 & other.0) | Kind::Text.bit())
    }

    /// Every kind in the set, in [`Kind::ALL`] order.
    pub fn iter(self) -> impl Iterator<Item = Kind> {
        Kind::ALL
            .into_iter()
            .filter(move |kind| self.contains(*kind))
    }
}

impl Default for Inputs {
    fn default() -> Self {
        Self::TEXT_AND_IMAGE
    }
}

impl FromIterator<Kind> for Inputs {
    fn from_iter<T: IntoIterator<Item = Kind>>(iter: T) -> Self {
        iter.into_iter().fold(Self::TEXT, Self::with)
    }
}

impl fmt::Debug for Inputs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

impl Serialize for Inputs {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let count = self.0.count_ones() as usize;
        let mut seq = serializer.serialize_seq(Some(count))?;
        for kind in self.iter() {
            seq.serialize_element(&kind)?;
        }
        seq.end()
    }
}

impl<'de> Deserialize<'de> for Inputs {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let kinds = Vec::<Kind>::deserialize(deserializer)?;
        let mut bits = 0_u8;
        for kind in kinds {
            let bit = kind.bit();
            if bits & bit != 0 {
                return Err(D::Error::custom("inputs must not repeat a kind"));
            }
            bits |= bit;
        }
        if bits & Kind::Text.bit() == 0 {
            return Err(D::Error::custom("inputs must include text"));
        }
        Ok(Self(bits))
    }
}

/// The closed set of 17 media formats the wires carry and magic-byte sniffing
/// recognises.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MediaType {
    /// Portable Network Graphics (`image/png`).
    Png,
    /// Joint Photographic Experts Group (`image/jpeg`).
    Jpeg,
    /// Graphics Interchange Format (`image/gif`).
    Gif,
    /// WebP (`image/webp`).
    Webp,
    /// Portable Document Format (`application/pdf`).
    Pdf,
    /// Waveform Audio (`audio/wav`).
    Wav,
    /// MPEG Audio Layer III (`audio/mpeg`).
    Mp3,
    /// Audio Interchange File Format (`audio/aiff`).
    Aiff,
    /// Advanced Audio Coding (`audio/aac`).
    Aac,
    /// Ogg audio (`audio/ogg`).
    Ogg,
    /// Free Lossless Audio Codec (`audio/flac`).
    Flac,
    /// MPEG-4 audio (`audio/mp4`).
    Mp4Audio,
    /// MPEG-4 video (`video/mp4`).
    Mp4,
    /// MPEG video (`video/mpeg`).
    Mpeg,
    /// `QuickTime` video (`video/quicktime`).
    QuickTime,
    /// `WebM` video (`video/webm`).
    Webm,
    /// Audio Video Interleave (`video/x-msvideo`).
    Avi,
}

impl MediaType {
    /// Every supported media type.
    pub const ALL: [Self; 17] = [
        Self::Png,
        Self::Jpeg,
        Self::Gif,
        Self::Webp,
        Self::Pdf,
        Self::Wav,
        Self::Mp3,
        Self::Aiff,
        Self::Aac,
        Self::Ogg,
        Self::Flac,
        Self::Mp4Audio,
        Self::Mp4,
        Self::Mpeg,
        Self::QuickTime,
        Self::Webm,
        Self::Avi,
    ];

    /// The input kind this format belongs to.
    #[must_use]
    pub const fn kind(self) -> Kind {
        match self {
            Self::Png | Self::Jpeg | Self::Gif | Self::Webp => Kind::Image,
            Self::Pdf => Kind::Pdf,
            Self::Wav
            | Self::Mp3
            | Self::Aiff
            | Self::Aac
            | Self::Ogg
            | Self::Flac
            | Self::Mp4Audio => Kind::Audio,
            Self::Mp4 | Self::Mpeg | Self::QuickTime | Self::Webm | Self::Avi => Kind::Video,
        }
    }

    /// The Internet Assigned Numbers Authority media type spelling.
    #[must_use]
    pub const fn media_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Gif => "image/gif",
            Self::Webp => "image/webp",
            Self::Pdf => "application/pdf",
            Self::Wav => "audio/wav",
            Self::Mp3 => "audio/mpeg",
            Self::Aiff => "audio/aiff",
            Self::Aac => "audio/aac",
            Self::Ogg => "audio/ogg",
            Self::Flac => "audio/flac",
            Self::Mp4Audio => "audio/mp4",
            Self::Mp4 => "video/mp4",
            Self::Mpeg => "video/mpeg",
            Self::QuickTime => "video/quicktime",
            Self::Webm => "video/webm",
            Self::Avi => "video/x-msvideo",
        }
    }

    /// The supported format matching `media_type` exactly, if any.
    #[must_use]
    pub fn from_media_type(media_type: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|format| format.media_type() == media_type)
    }
}

/// One binary media part carried in a user message or tool result.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Media {
    /// What format the bytes hold.
    pub media_type: MediaType,
    /// The file's bytes.
    pub data: Bytes,
    /// The file's name, when the sender named it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl Media {
    /// Unnamed media of `media_type` holding `data`.
    #[must_use]
    pub const fn new(media_type: MediaType, data: Bytes) -> Self {
        Self {
            media_type,
            data,
            name: None,
        }
    }

    /// The same media labelled with `name`.
    #[must_use]
    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// The input kind of this media part.
    #[must_use]
    pub const fn kind(&self) -> Kind {
        self.media_type.kind()
    }
}

impl fmt::Debug for Media {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Media")
            .field("media_type", &self.media_type)
            .field("name", &self.name)
            .field("bytes", &self.data.len())
            .finish()
    }
}

/// One part of a user message or tool result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Part {
    /// Plain text.
    Text(String),
    /// A media attachment.
    Media(Media),
}

impl Part {
    /// A text part.
    #[must_use]
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text(text.into())
    }

    /// A media part.
    #[must_use]
    pub const fn media(media: Media) -> Self {
        Self::Media(media)
    }

    /// The text when this part is [`Part::Text`].
    #[must_use]
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text.as_str()),
            Self::Media(_) => None,
        }
    }

    /// The media when this part is [`Part::Media`].
    #[must_use]
    pub const fn as_media(&self) -> Option<&Media> {
        match self {
            Self::Text(_) => None,
            Self::Media(media) => Some(media),
        }
    }
}
