use crate::{audio, config, telegram};
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::post,
    Json, Router,
};
use base64::Engine;
use common::Payload;
use std::sync::Arc;

pub struct AppState {
    pub token: String,
    pub routing: config::Routing,
    pub ffmpeg_path: String,
    pub telegram: Arc<telegram::Telegram>,
}

pub fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/ingest", post(ingest))
        .with_state(state)
}

fn authorized(headers: &HeaderMap, token: &str) -> bool {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(|v| v == format!("Bearer {token}"))
        .unwrap_or(false)
}

async fn ingest(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(payload): Json<Payload>,
) -> StatusCode {
    if !authorized(&headers, &state.token) {
        return StatusCode::UNAUTHORIZED;
    }
    let chat_id = state.routing.resolve(&payload.routing_key).to_string();

    let body = if payload.text.is_empty() {
        payload.subject.clone()
    } else {
        format!("{}\n\n{}", payload.subject, payload.text)
    };
    if let Err(e) = state.telegram.send_message(&chat_id, &body).await {
        tracing::error!(error = %e, "telegram sendMessage failed");
        return StatusCode::BAD_GATEWAY;
    }

    if let Some(att) = payload.audio {
        let Ok(wav) = base64::engine::general_purpose::STANDARD.decode(att.data_b64.as_bytes())
        else {
            tracing::error!("invalid base64 audio");
            return StatusCode::BAD_REQUEST;
        };
        let result = match audio::prepare(&state.ffmpeg_path, &wav) {
            audio::PreparedAudio::Voice(ogg) => {
                state
                    .telegram
                    .send_voice(&chat_id, ogg, &payload.subject)
                    .await
            }
            audio::PreparedAudio::Audio(wav) => {
                state
                    .telegram
                    .send_audio(&chat_id, wav, &payload.subject)
                    .await
            }
        };
        if let Err(e) = result {
            tracing::error!(error = %e, "telegram audio send failed");
            return StatusCode::BAD_GATEWAY;
        }
    }
    StatusCode::OK
}
