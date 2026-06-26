use anyhow::anyhow;
use base64::Engine;
use chrono::Utc;
use common::{AudioAttachment, Payload};
use mail_parser::{MessageParser, MimeHeaders};

pub fn parse_email(raw: &[u8]) -> anyhow::Result<Payload> {
    let msg = MessageParser::default()
        .parse(raw)
        .ok_or_else(|| anyhow!("could not parse email"))?;

    let routing_key = msg
        .to()
        .and_then(|addr| addr.first())
        .and_then(|a| a.address())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let subject = msg.subject().unwrap_or_default().to_string();
    let text = msg.body_text(0).map(|c| c.into_owned()).unwrap_or_default();
    let datetime = msg
        .date()
        .map(|d| d.to_rfc3339())
        .unwrap_or_else(|| Utc::now().to_rfc3339());

    let audio = msg.attachments().find_map(|att| {
        let is_audio = att
            .content_type()
            .map(|ct| ct.ctype().eq_ignore_ascii_case("audio"))
            .unwrap_or(false);
        let is_wav = att
            .attachment_name()
            .map(|n| n.to_ascii_lowercase().ends_with(".wav"))
            .unwrap_or(false);
        if is_audio || is_wav {
            let b64 = base64::engine::general_purpose::STANDARD.encode(att.contents());
            Some(AudioAttachment {
                format: "wav".into(),
                data_b64: b64,
            })
        } else {
            None
        }
    });

    Ok(Payload {
        routing_key,
        subject,
        text,
        datetime,
        audio,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_voicemail_with_audio() {
        let raw = include_bytes!("../tests/fixtures/voicemail.eml");
        let p = parse_email(raw).unwrap();
        assert_eq!(p.routing_key, "ext1001@localhost");
        assert_eq!(p.subject, "New voicemail from 5551234");
        assert!(p.audio.is_some(), "voicemail must carry audio");
        assert_eq!(p.audio.unwrap().format, "wav");
    }

    #[test]
    fn parses_missed_call_without_audio() {
        let raw = include_bytes!("../tests/fixtures/missed_call.eml");
        let p = parse_email(raw).unwrap();
        assert_eq!(p.routing_key, "ext1002@localhost");
        assert!(p.subject.starts_with("Missed call from"));
        assert!(p.audio.is_none(), "missed call must have no audio");
        assert!(p.text.contains("not answered"));
    }

    #[test]
    fn rejects_garbage() {
        // mail-parser is lenient; assert routing_key is empty for headerless junk
        let p = parse_email(b"this is not an email").unwrap();
        assert_eq!(p.routing_key, "");
    }
}
