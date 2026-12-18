//! Connection input capability intersection and deterministic not-sent substitution.

use std::sync::{Arc, Mutex};

use bytes::Bytes;
use futures_util::StreamExt as _;

use super::{Connected, Generation, KEY, MODEL, Physical, request};
use crate::wire::{Api, Route};
use crate::{Inputs, Kind, Media, MediaType, Message, Model as _, Part};

// A connection never claims a kind its wire cannot send, and substitutes the
// named not-sent line instead of rig's generic placeholder.
#[tokio::test]
async fn a_connection_never_claims_a_kind_it_cannot_send() {
    let cases = [
        (
            Api::Messages,
            None,
            Inputs::TEXT.with(Kind::Audio),
            Kind::Audio,
            Media::new(MediaType::Wav, Bytes::from_static(b"RIFF")).with_name("clip.wav"),
            "[audio \\\"clip.wav\\\" not sent: this request cannot carry audio]",
        ),
        (
            Api::Chat,
            Some("deepseek"),
            Inputs::TEXT_AND_IMAGE,
            Kind::Image,
            Media::new(MediaType::Png, Bytes::from_static(b"\x89PNG")).with_name("shot.png"),
            "[image \\\"shot.png\\\" not sent: this request cannot carry image]",
        ),
    ];
    for (api, dialect, configured, dropped, media, expected) in cases {
        let route = Route::new(api, "https://api.example/v1", dialect, 37, 8192).unwrap();
        let physical = Arc::new(Physical {
            paths: Mutex::default(),
            models: Mutex::default(),
            bodies: Mutex::default(),
            generation: Generation::Truncated,
        });
        let conn = Connected::new(route, MODEL, KEY, Arc::clone(&physical)).with_inputs(configured);
        assert!(!conn.inputs().contains(dropped), "{api:?} {dialect:?}");
        let msgs = [Message::user_parts(vec![
            Part::text("check"),
            Part::media(media),
        ])];
        let _: Vec<_> = conn.stream(request(&msgs)).collect().await;
        assert!(
            physical.bodies.lock().unwrap().join("").contains(expected),
            "{api:?} {dialect:?}"
        );
    }
}
