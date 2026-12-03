use crate::db::Db;
use reqwest::{blocking::Client, redirect::Policy, Url};
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
use std::time::Duration;

pub(crate) const ELEVENLABS_SPEECH_URL: &str = "https://api.elevenlabs.io/v1/speech-to-text";

#[derive(Clone, Copy)]
pub(crate) enum Endpoint {
    Chat,
    Speech,
}

impl Endpoint {
    fn route(self) -> &'static str {
        match self {
            Self::Chat => "/chat/completions",
            Self::Speech => "/audio/transcriptions",
        }
    }

    pub(crate) fn file(self) -> &'static str {
        match self {
            Self::Chat => "llm-connection.json",
            Self::Speech => "asr-connection.json",
        }
    }
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Connection {
    pub base_url: String,
    pub model: String,
    pub api_key: String,
}

#[derive(Serialize)]
pub(crate) struct ConnectionStatus {
    base_url: String,
    model: String,
    has_api_key: bool,
}

impl Connection {
    pub fn status(&self) -> ConnectionStatus {
        ConnectionStatus {
            base_url: self.base_url.clone(),
            model: self.model.clone(),
            has_api_key: !self.api_key.is_empty(),
        }
    }

    pub(crate) fn is_elevenlabs_speech(&self) -> bool {
        Url::parse(self.base_url.trim()).is_ok_and(|url| is_elevenlabs_host(&url))
    }

    pub fn normalize(&mut self, kind: Endpoint) -> Result<(), String> {
        let endpoint = endpoint_url(self.base_url.trim(), kind)?;
        self.base_url = endpoint
            .as_str()
            .strip_suffix(kind.route())
            .unwrap_or(endpoint.as_str())
            .to_string();
        self.model = self.model.trim().to_string();
        self.api_key = self.api_key.trim().to_string();
        if self.model.is_empty() {
            return Err("Enter a model ID".into());
        }
        if reqwest::header::HeaderValue::from_str(&self.api_key).is_err() {
            return Err("The API key contains invalid characters".into());
        }
        Ok(())
    }

    pub fn complete(&self, messages: &[crate::ollama::ChatMessage]) -> Result<String, String> {
        #[derive(Deserialize)]
        struct Reply {
            choices: Vec<Choice>,
        }
        #[derive(Deserialize)]
        struct Choice {
            message: Message,
            finish_reason: Option<String>,
        }
        #[derive(Deserialize)]
        struct Message {
            content: Option<String>,
        }

        let request =
            self.request(Endpoint::Chat, Duration::from_secs(60))?
                .json(&serde_json::json!({
                    "model": self.model,
                    "messages": messages,
                    "stream": false,
                }));
        let response = request.send().map_err(|error| {
            if error.is_timeout() {
                "The LLM request timed out"
            } else {
                "Could not reach the LLM endpoint"
            }
        })?;
        if !response.status().is_success() {
            return Err(format!(
                "LLM endpoint returned HTTP {}",
                response.status().as_u16()
            ));
        }
        let reply: Reply = response
            .json()
            .map_err(|_| "The endpoint returned an invalid chat completion")?;
        let choice = reply
            .choices
            .into_iter()
            .next()
            .ok_or("The LLM returned no completion")?;
        if matches!(
            choice.finish_reason.as_deref(),
            Some("length" | "content_filter")
        ) {
            return Err("The LLM returned an incomplete response".into());
        }
        choice
            .message
            .content
            .filter(|text| !text.trim().is_empty())
            .ok_or_else(|| "The LLM returned no text".into())
    }

    pub(crate) fn request(
        &self,
        kind: Endpoint,
        timeout: Duration,
    ) -> Result<reqwest::blocking::RequestBuilder, String> {
        static CLIENT: OnceLock<Result<Client, reqwest::Error>> = OnceLock::new();
        let client = CLIENT
            .get_or_init(|| {
                Client::builder()
                    .redirect(Policy::none())
                    .no_proxy()
                    .connect_timeout(Duration::from_secs(10))
                    .build()
            })
            .as_ref()
            .map_err(|_| "Could not initialize the provider client")?;
        let endpoint = endpoint_url(&self.base_url, kind)?;
        let elevenlabs = matches!(kind, Endpoint::Speech) && is_elevenlabs_host(&endpoint);
        let mut request = client.post(endpoint).timeout(timeout);
        if elevenlabs {
            if self.api_key.is_empty() {
                return Err("Enter an ElevenLabs API key in Speech Models".into());
            }
            let mut key = reqwest::header::HeaderValue::from_str(&self.api_key)
                .map_err(|_| "The ElevenLabs API key contains invalid characters")?;
            key.set_sensitive(true);
            request = request.header("xi-api-key", key);
        } else if !self.api_key.is_empty() {
            request = request.bearer_auth(&self.api_key);
        }
        Ok(request)
    }
}

fn is_elevenlabs_host(url: &Url) -> bool {
    url.host_str() == Some("api.elevenlabs.io")
}

fn endpoint_url(base: &str, kind: Endpoint) -> Result<Url, String> {
    let mut url = Url::parse(base).map_err(|_| "Enter a valid provider base URL")?;
    let loopback = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if url.host().is_none() || !(url.scheme() == "https" || (url.scheme() == "http" && loopback)) {
        return Err("Use HTTPS for remote endpoints or HTTP on localhost".into());
    }
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("Enter a base URL without credentials, a query, or a fragment".into());
    }
    let path = url.path().trim_end_matches('/');
    if matches!(kind, Endpoint::Speech) && is_elevenlabs_host(&url) {
        if url.port().is_some() || !matches!(path, "" | "/v1" | "/v1/speech-to-text") {
            return Err("Use https://api.elevenlabs.io/v1/speech-to-text for ElevenLabs".into());
        }
        return Url::parse(ELEVENLABS_SPEECH_URL).map_err(|_| "Invalid ElevenLabs endpoint".into());
    }
    if !path.ends_with(kind.route()) {
        let other = match kind {
            Endpoint::Chat => Endpoint::Speech,
            Endpoint::Speech => Endpoint::Chat,
        };
        if path.ends_with(other.route()) {
            return Err("Enter the API base URL or the matching endpoint".into());
        }
        url.set_path(&format!("{path}{}", kind.route()));
    } else {
        url.set_path(&path.to_owned());
    }
    Ok(url)
}

pub(crate) fn summarize(
    db: &Db,
    settings: &crate::db::Settings,
    transcript: &str,
    progress: impl FnMut(usize, usize),
    cancelled: impl Fn() -> bool,
) -> Result<Option<crate::ollama::MeetingAnalysis>, String> {
    if settings.meeting_compatible_llm {
        let connection = db
            .get_connection(Endpoint::Chat)?
            .ok_or("Configure the custom LLM in Intelligence")?;
        crate::ollama::summarize_with(transcript, &settings.custom_prompt, progress, |prompt| {
            if cancelled() {
                return Err(crate::ollama::CLEANUP_CANCELLED.into());
            }
            connection.complete(&[crate::ollama::ChatMessage {
                role: "user".into(),
                content: prompt.into(),
            }])
        })
        .map(Some)
    } else if let Some(model) = settings
        .meeting_ollama_model
        .as_deref()
        .or(settings.ollama_model.as_deref())
    {
        crate::ollama::summarize_meeting(
            model,
            transcript,
            &settings.custom_prompt,
            progress,
            cancelled,
        )
        .map(Some)
    } else {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elevenlabs_uses_its_official_route_and_key_header() {
        for base in [
            "https://api.elevenlabs.io",
            "https://api.elevenlabs.io/v1",
            ELEVENLABS_SPEECH_URL,
        ] {
            let mut connection = Connection {
                base_url: base.into(),
                model: "scribe_v3".into(),
                api_key: "test-key".into(),
            };
            connection.normalize(Endpoint::Speech).unwrap();
            let request = connection
                .request(Endpoint::Speech, Duration::from_secs(1))
                .unwrap()
                .build()
                .unwrap();
            assert_eq!(request.url().as_str(), ELEVENLABS_SPEECH_URL);
            assert_eq!(request.headers()["xi-api-key"], "test-key");
            assert!(!request.headers().contains_key("authorization"));
        }
        assert!(endpoint_url("https://api.elevenlabs.io:8443/v1", Endpoint::Speech).is_err());
    }

    #[test]
    fn only_https_or_loopback_and_no_embedded_secrets() {
        for url in [
            "http://example.com/v1",
            "https://secret@example.com",
            "https://example.com/v1?api_key=secret",
        ] {
            assert!(endpoint_url(url, Endpoint::Chat).is_err());
        }
        for url in [
            "https://example.com/v1/",
            "https://example.com/v1/chat/completions/",
        ] {
            assert_eq!(
                endpoint_url(url, Endpoint::Chat).unwrap().as_str(),
                "https://example.com/v1/chat/completions"
            );
        }
        assert!(endpoint_url("http://127.0.0.1:8080/v1", Endpoint::Chat).is_ok());
    }

    #[test]
    fn sends_chat_completion_to_the_configured_endpoint() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&mut socket);
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            assert_eq!(
                request_line.trim_end(),
                "POST /v1/chat/completions HTTP/1.1"
            );
            let mut length = 0;
            let mut authorization = String::new();
            for line in reader.by_ref().lines() {
                let line = line.unwrap();
                if line.is_empty() {
                    break;
                }
                let (name, value) = line.split_once(':').unwrap();
                if name.eq_ignore_ascii_case("content-length") {
                    length = value.trim().parse().unwrap();
                }
                if name.eq_ignore_ascii_case("authorization") {
                    authorization = value.trim().into();
                }
            }
            assert_eq!(authorization, "Bearer dummy-key");
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let request: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(request["model"], "demo-model");
            assert_eq!(request["messages"][0]["content"], "test transcript");
            let response = r#"{"choices":[{"message":{"content":"clean transcript"},"finish_reason":"stop"}]}"#;
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{}", response.len(), response).unwrap();
        });

        let connection = Connection {
            base_url,
            model: "demo-model".into(),
            api_key: "dummy-key".into(),
        };
        let response = connection.complete(&[crate::ollama::ChatMessage {
            role: "user".into(),
            content: "test transcript".into(),
        }]);
        server.join().unwrap();
        assert_eq!(response.unwrap(), "clean transcript");
    }

    #[test]
    fn status_excludes_key() {
        let config = Connection {
            base_url: "https://example.com/v1".into(),
            model: "model".into(),
            api_key: "secret".into(),
        };
        let status = serde_json::to_value(config.status()).unwrap();
        assert_eq!(status["has_api_key"], true);
        assert!(status.get("api_key").is_none());
    }
}
