use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Payload {
    pub routing_key: String,
    pub subject: String,
    pub text: String,
    pub datetime: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio: Option<AudioAttachment>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioAttachment {
    pub format: String,
    pub data_b64: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_without_audio_omits_field() {
        let p = Payload {
            routing_key: "ext1001@localhost".into(),
            subject: "Missed call from John".into(),
            text: "body".into(),
            datetime: "2026-06-26T11:39:00Z".into(),
            audio: None,
        };
        let json = serde_json::to_string(&p).unwrap();
        assert!(
            !json.contains("audio"),
            "audio field must be omitted when None"
        );
        let back: Payload = serde_json::from_str(&json).unwrap();
        assert_eq!(p, back);
    }

    #[test]
    fn payload_with_audio_roundtrips() {
        let p = Payload {
            routing_key: "ext1001@localhost".into(),
            subject: "New voicemail".into(),
            text: "body".into(),
            datetime: "2026-06-26T11:39:00Z".into(),
            audio: Some(AudioAttachment {
                format: "wav".into(),
                data_b64: "QUJD".into(),
            }),
        };
        let json = serde_json::to_string(&p).unwrap();
        let back: Payload = serde_json::from_str(&json).unwrap();
        assert_eq!(p, back);
    }
}
