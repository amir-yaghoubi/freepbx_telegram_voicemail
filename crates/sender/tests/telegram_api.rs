use httpmock::prelude::*;

#[path = "../src/telegram.rs"]
mod telegram;

#[tokio::test]
async fn send_message_hits_correct_endpoint() {
    let server = MockServer::start_async().await;
    let m = server
        .mock_async(|when, then| {
            when.method(POST).path("/bot12345:ABC/sendMessage");
            then.status(200).body("{\"ok\":true}");
        })
        .await;

    let tg = telegram::Telegram::new("12345:ABC", None)
        .unwrap()
        .with_api_base(server.base_url());
    tg.send_message("-100chat", "hello").await.unwrap();
    m.assert_async().await;
}

#[tokio::test]
async fn send_voice_uses_multipart_sendvoice() {
    let server = MockServer::start_async().await;
    let m = server
        .mock_async(|when, then| {
            when.method(POST).path("/bot12345:ABC/sendVoice");
            then.status(200).body("{\"ok\":true}");
        })
        .await;

    let tg = telegram::Telegram::new("12345:ABC", None)
        .unwrap()
        .with_api_base(server.base_url());
    tg.send_voice("-100chat", b"oggdata".to_vec(), "New voicemail")
        .await
        .unwrap();
    m.assert_async().await;
}
