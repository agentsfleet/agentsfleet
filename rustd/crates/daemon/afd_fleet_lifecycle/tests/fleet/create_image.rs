//! First-message image bytes belong to the fleet's creation receipt and its queued turn.

use af_core::error_code;
use af_wire::turn::MessageImage;

use super::fixture::{Fixture, now, valid};
use super::mint;

const RED_PIXEL: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";
const BLUE_PIXEL: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgYPgPAAEDAQAIicLsAAAAAElFTkSuQmCC";

#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn retrying_an_image_first_message_preserves_the_turn_and_refuses_different_bytes() {
    let f = Fixture::create().await;
    let operation = mint();
    let request = |data: &str| {
        let mut request = f.request(&operation);
        request.images.push(MessageImage {
            media_type: "image/png".to_owned(),
            data: data.to_owned(),
        });
        valid(request)
    };
    let red = request(RED_PIXEL);
    let first = f
        .creations
        .create(f.access(), &red, now())
        .await
        .expect("first message");
    let retry = f
        .creations
        .create(f.access(), &red, now())
        .await
        .expect("same image");
    assert!(retry.replayed);
    assert_eq!(retry.turn_id, first.turn_id);

    let changed = f
        .creations
        .create(f.access(), &request(BLUE_PIXEL), now())
        .await
        .expect_err("same operation with different image bytes");
    assert_eq!(changed.code(), error_code::FLEET_REPLAY);
    let saved: String =
        sqlx::query_scalar("SELECT request_json::text FROM thread.turns WHERE id=$1")
            .bind(&first.turn_id)
            .fetch_one(&mut *f.connection().await)
            .await
            .expect("stored first message");
    assert_eq!(af_wire::turn::images_of(&saved), red.images);
    assert_eq!(f.counts().await, (1, 1, 1));
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn an_image_first_message_on_a_chat_model_is_refused_and_writes_nothing() {
    let mut f = Fixture::create().await;
    let chat = f.chat_model().await;
    let named: String =
        sqlx::query_scalar("SELECT model_name FROM model.tenant_models WHERE id=$1")
            .bind(&chat)
            .fetch_one(&mut *f.connection().await)
            .await
            .expect("the registered chat model");
    let mut request = f.request(&mint());
    request.model_ref = Some(chat.to_string());
    request.images.push(MessageImage {
        media_type: "image/png".to_owned(),
        data: RED_PIXEL.to_owned(),
    });

    let refused = f
        .creations
        .create(f.access(), &valid(request), now())
        .await
        .expect_err("a chat model cannot receive the image");

    assert_eq!(refused.code(), error_code::MESSAGE_IMAGE_UNSUPPORTED);
    assert_eq!(refused.image_model(), Some(named.as_str()));
    assert_eq!(f.counts().await, (0, 0, 0));
    f.cleanup().await;
}
