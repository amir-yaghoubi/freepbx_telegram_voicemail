use axum::body::Body;
use axum::http::{Request, StatusCode};
use httpmock::prelude::*;
use std::collections::HashMap;
use std::sync::Arc;
use tower::ServiceExt;

#[path = "../src/audio.rs"]
mod audio;
#[path = "../src/config.rs"]
mod config;
#[path = "../src/server.rs"]
mod server;
#[path = "../src/telegram.rs"]
mod telegram;

fn state(api_base: String) -> Arc<server::AppState> {
    let mut map = HashMap::new();
    map.insert("ext1001@localhost".to_string(), "-100one".to_string());
    let tg = telegram::Telegram::new("12345:ABC", None)
        .unwrap()
        .with_api_base(api_base);
    Arc::new(server::AppState {
        token: "secret".into(),
        routing: config::Routing {
            default_chat_id: "-100default".into(),
            map,
        },
        ffmpeg_path: "ffmpeg".into(),
        telegram: Arc::new(tg),
    })
}

fn post_json(token: Option<&str>, body: &str) -> Request<Body> {
    let mut b = Request::builder()
        .method("POST")
        .uri("/ingest")
        .header("content-type", "application/json");
    if let Some(t) = token {
        b = b.header("authorization", format!("Bearer {t}"));
    }
    b.body(Body::from(body.to_string())).unwrap()
}

#[tokio::test]
async fn rejects_missing_token() {
    let app = server::router(state("http://127.0.0.1:1".into()));
    let resp = app
        .oneshot(post_json(
            None,
            r#"{"routing_key":"x","subject":"s","text":"t","datetime":"d"}"#,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn forwards_text_message_to_mapped_chat() {
    let server = MockServer::start_async().await;
    let m = server
        .mock_async(|when, then| {
            when.method(POST)
                .path("/bot12345:ABC/sendMessage")
                .body_contains("-100one");
            then.status(200).body("{\"ok\":true}");
        })
        .await;

    let app = server::router(state(server.base_url()));
    let resp = app
        .oneshot(post_json(
            Some("secret"),
            r#"{"routing_key":"ext1001@localhost","subject":"Missed call","text":"body","datetime":"d"}"#,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    m.assert_async().await;
}
