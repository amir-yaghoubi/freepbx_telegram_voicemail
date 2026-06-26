use reqwest::multipart::{Form, Part};

pub struct Telegram {
    client: reqwest::Client,
    api_base: String,
    bot_token: String,
}

impl Telegram {
    pub fn new(bot_token: &str, proxy: Option<&str>) -> anyhow::Result<Self> {
        let mut b = reqwest::Client::builder();
        if let Some(p) = proxy {
            b = b.proxy(reqwest::Proxy::all(p)?);
        }
        Ok(Self {
            client: b.build()?,
            api_base: "https://api.telegram.org".to_string(),
            bot_token: bot_token.to_string(),
        })
    }

    // Used by integration tests to point at a mock server.
    #[allow(dead_code)]
    pub fn with_api_base(mut self, base: String) -> Self {
        self.api_base = base;
        self
    }

    fn url(&self, method: &str) -> String {
        format!("{}/bot{}/{}", self.api_base, self.bot_token, method)
    }

    pub async fn send_message(&self, chat_id: &str, text: &str) -> anyhow::Result<()> {
        let resp = self
            .client
            .post(self.url("sendMessage"))
            .form(&[("chat_id", chat_id), ("text", text)])
            .send()
            .await?;
        resp.error_for_status()?;
        Ok(())
    }

    pub async fn send_voice(
        &self,
        chat_id: &str,
        ogg: Vec<u8>,
        caption: &str,
    ) -> anyhow::Result<()> {
        self.send_media("sendVoice", "voice", "voicemail.ogg", chat_id, ogg, caption)
            .await
    }

    // Called from server.rs for the PreparedAudio::Audio fallback path; integration
    // tests only exercise the Voice path, so this appears unused to the test binary.
    #[allow(dead_code)]
    pub async fn send_audio(
        &self,
        chat_id: &str,
        wav: Vec<u8>,
        caption: &str,
    ) -> anyhow::Result<()> {
        self.send_media("sendAudio", "audio", "voicemail.wav", chat_id, wav, caption)
            .await
    }

    async fn send_media(
        &self,
        method: &str,
        field: &str,
        filename: &'static str,
        chat_id: &str,
        bytes: Vec<u8>,
        caption: &str,
    ) -> anyhow::Result<()> {
        let part = Part::bytes(bytes).file_name(filename);
        let form = Form::new()
            .text("chat_id", chat_id.to_string())
            .text("caption", caption.to_string())
            .part(field.to_string(), part);
        let resp = self
            .client
            .post(self.url(method))
            .multipart(form)
            .send()
            .await?;
        resp.error_for_status()?;
        Ok(())
    }
}
