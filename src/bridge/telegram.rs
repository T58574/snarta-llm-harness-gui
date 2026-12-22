//! Minimal synchronous Telegram Bot API client over `ureq`.
//!
//! Deliberately no async runtime: the bridge is a background thread, and the
//! only dependencies the app already has (ureq + serde_json) cover polling,
//! posting, and file downloads.

use serde::Deserialize;
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct TelegramClient {
    token: String,
    agent: ureq::Agent,
}

#[derive(Debug, Deserialize)]
#[allow(dead_code)]
pub struct PhotoSize {
    pub file_id: String,
    pub file_unique_id: String,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub file_size: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[allow(dead_code)]
pub struct Message {
    pub message_id: i64,
    pub chat: Chat,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub caption: Option<String>,
    #[serde(default)]
    pub photo: Option<Vec<PhotoSize>>,
    #[serde(default)]
    pub document: Option<Document>,
}

#[derive(Debug, Deserialize)]
#[allow(dead_code)]
pub struct Document {
    pub file_id: String,
    #[serde(default)]
    pub file_name: Option<String>,
    #[serde(default)]
    pub mime_type: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Chat {
    pub id: i64,
}

#[derive(Debug, Deserialize)]
pub struct Update {
    pub update_id: i64,
    #[serde(default)]
    pub message: Option<Message>,
}

impl TelegramClient {
    pub fn new(token: String) -> Self {
        Self {
            token,
            agent: ureq::Agent::config_builder()
                .timeout_global(Some(std::time::Duration::from_secs(60)))
                .build()
                .into(),
        }
    }

    fn api_url(&self, method: &str) -> String {
        format!("https://api.telegram.org/bot{}/{}", self.token, method)
    }

    fn post_json<T: serde::de::DeserializeOwned>(
        &self,
        method: &str,
        body: &serde_json::Value,
    ) -> Result<T, String> {
        let mut resp = self
            .agent
            .post(&self.api_url(method))
            .send_json(body.clone())
            .map_err(|e| format!("{method} transport: {e}"))?;
        let envelope: serde_json::Value = resp
            .body_mut()
            .read_json()
            .map_err(|e| format!("{method} decode: {e}"))?;
        if envelope.get("ok").and_then(serde_json::Value::as_bool) != Some(true) {
            return Err(format!(
                "{method} failed: {}",
                envelope
                    .get("description")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("unknown error")
            ));
        }
        serde_json::from_value(envelope.get("result").cloned().unwrap_or_default())
            .map_err(|e| format!("{method} result: {e}"))
    }

    fn get_json<T: serde::de::DeserializeOwned>(
        &self,
        method: &str,
        query: &[(&str, String)],
    ) -> Result<T, String> {
        let mut req = self.agent.get(&self.api_url(method));
        for (k, v) in query {
            req = req.query(k, v);
        }
        let mut resp = req.call().map_err(|e| format!("{method} transport: {e}"))?;
        let envelope: serde_json::Value = resp
            .body_mut()
            .read_json()
            .map_err(|e| format!("{method} decode: {e}"))?;
        if envelope.get("ok").and_then(serde_json::Value::as_bool) != Some(true) {
            return Err(format!(
                "{method} failed: {}",
                envelope
                    .get("description")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("unknown error")
            ));
        }
        serde_json::from_value(envelope.get("result").cloned().unwrap_or_default())
            .map_err(|e| format!("{method} result: {e}"))
    }

    /// Long-poll for updates. `timeout_secs` bounds a single request; the
    /// caller loops. Returns an empty vec on transient transport errors so a
    /// flaky connection never kills the poll loop.
    pub fn get_updates(&self, offset: i64, timeout_secs: u64) -> Vec<Update> {
        let body = serde_json::json!({
            "offset": offset,
            "timeout": timeout_secs,
            "allowed_updates": ["message"],
        });
        self.post_json::<Vec<Update>>("getUpdates", &body)
            .unwrap_or_default()
    }

    pub fn send_message(&self, chat_id: i64, text: &str) -> Result<i64, String> {
        let body = serde_json::json!({
            "chat_id": chat_id,
            "text": text,
            "parse_mode": "HTML",
            "disable_web_page_preview": true,
        });
        let resp: serde_json::Value = self.post_json("sendMessage", &body)?;
        resp.get("message_id")
            .and_then(serde_json::Value::as_i64)
            .ok_or_else(|| "sendMessage: no message_id".to_string())
    }

    /// Best-effort edit; failures (message gone, unchanged, flood) are
    /// ignored by design: the next flush or final send will correct it.
    pub fn edit_message(&self, chat_id: i64, message_id: i64, text: &str) -> Result<(), String> {
        let body = serde_json::json!({
            "chat_id": chat_id,
            "message_id": message_id,
            "text": text,
            "parse_mode": "HTML",
            "disable_web_page_preview": true,
        });
        self.post_json::<serde_json::Value>("editMessageText", &body)?;
        Ok(())
    }

    pub fn send_chat_action(&self, chat_id: i64, action: &str) -> Result<(), String> {
        let body = serde_json::json!({ "chat_id": chat_id, "action": action });
        self.post_json::<serde_json::Value>("sendChatAction", &body)?;
        Ok(())
    }

    pub fn get_file_path(&self, file_id: &str) -> Result<String, String> {
        #[derive(Deserialize)]
        struct FileInfo {
            file_path: String,
        }
        let info: FileInfo =
            self.get_json("getFile", &[("file_id", file_id.to_string())])?;
        Ok(info.file_path)
    }

    /// Download `file_id` into `dir`, returning the local path. The file
    /// name comes from the server-reported `file_path`; it is sanitized to a
    /// single component before joining, so a hostile path cannot escape.
    pub fn download_file(&self, file_id: &str, dir: &Path) -> Result<PathBuf, String> {
        let file_path = self.get_file_path(file_id)?;
        let name = Path::new(&file_path)
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty() && *n != "." && *n != "..")
            .ok_or_else(|| format!("bad file_path '{file_path}'"))?;
        std::fs::create_dir_all(dir).map_err(|e| format!("mkdir: {e}"))?;
        let dest = dir.join(name);
        let url = format!("https://api.telegram.org/file/bot{}/{}", self.token, file_path);
        let mut resp = self
            .agent
            .get(&url)
            .call()
            .map_err(|e| format!("download transport: {e}"))?;
        let mut bytes = Vec::new();
        resp.body_mut()
            .as_reader()
            .read_to_end(&mut bytes)
            .map_err(|e| format!("download read: {e}"))?;
        std::fs::write(&dest, bytes).map_err(|e| format!("download write: {e}"))?;
        Ok(dest)
    }
}
