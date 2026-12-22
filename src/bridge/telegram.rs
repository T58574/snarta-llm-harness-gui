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
    proxy_label: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ApiError {
    pub status: Option<u16>,
    pub description: String,
}

impl ApiError {
    pub fn is_not_modified(&self) -> bool {
        self.description
            .to_ascii_lowercase()
            .contains("message is not modified")
    }

    pub fn is_message_missing(&self) -> bool {
        let d = self.description.to_ascii_lowercase();
        d.contains("message to edit not found") || d.contains("message_id_invalid")
    }

    pub fn is_rate_limited(&self) -> bool {
        self.status == Some(429)
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.status {
            Some(code) => write!(f, "HTTP {code}: {}", self.description),
            None => write!(f, "{}", self.description),
        }
    }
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
    pub file_unique_id: Option<String>,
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
    #[allow(dead_code)]
    pub fn new(token: String) -> Self {
        Self::with_proxy(token, "")
    }

    pub fn with_proxy(token: String, explicit_proxy: &str) -> Self {
        let (proxy, proxy_label) = resolve_proxy(explicit_proxy);
        let mut builder = ureq::Agent::config_builder()
            .timeout_connect(Some(std::time::Duration::from_secs(10)))
            .timeout_global(Some(std::time::Duration::from_secs(60)))
            .http_status_as_error(false);
        if let Some(p) = proxy {
            builder = builder.proxy(Some(p));
        }
        Self {
            token,
            agent: builder.build().into(),
            proxy_label,
        }
    }

    pub fn proxy_label(&self) -> Option<&str> {
        self.proxy_label.as_deref()
    }

    pub fn redact(&self, text: &str) -> String {
        if self.token.is_empty() {
            return text.to_string();
        }
        text.replace(&self.token, "<REDACTED>")
    }

    fn api_url(&self, method: &str) -> String {
        format!("https://api.telegram.org/bot{}/{}", self.token, method)
    }

    fn decode_envelope<T: serde::de::DeserializeOwned>(
        &self,
        method: &str,
        status: u16,
        body: &mut ureq::Body,
    ) -> Result<T, ApiError> {
        let envelope: serde_json::Value = body.read_json().map_err(|e| ApiError {
            status: Some(status),
            description: self.redact(&format!("{method} decode: {e}")),
        })?;
        if envelope.get("ok").and_then(serde_json::Value::as_bool) != Some(true) {
            let description = envelope
                .get("description")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("unknown error");
            return Err(ApiError {
                status: Some(status),
                description: self.redact(description),
            });
        }
        serde_json::from_value(envelope.get("result").cloned().unwrap_or_default()).map_err(|e| {
            ApiError {
                status: Some(status),
                description: self.redact(&format!("{method} result: {e}")),
            }
        })
    }

    fn post_json<T: serde::de::DeserializeOwned>(
        &self,
        method: &str,
        body: &serde_json::Value,
    ) -> Result<T, ApiError> {
        let mut resp = self
            .agent
            .post(&self.api_url(method))
            .send_json(body.clone())
            .map_err(|e| ApiError {
                status: None,
                description: self.redact(&format!("{method} transport: {e}")),
            })?;
        let status = resp.status().as_u16();
        self.decode_envelope(method, status, resp.body_mut())
    }

    fn get_json<T: serde::de::DeserializeOwned>(
        &self,
        method: &str,
        query: &[(&str, String)],
    ) -> Result<T, ApiError> {
        let mut req = self.agent.get(&self.api_url(method));
        for (k, v) in query {
            req = req.query(k, v);
        }
        let mut resp = req.call().map_err(|e| ApiError {
            status: None,
            description: self.redact(&format!("{method} transport: {e}")),
        })?;
        let status = resp.status().as_u16();
        self.decode_envelope(method, status, resp.body_mut())
    }

    pub fn get_me(&self) -> Result<Option<String>, ApiError> {
        #[derive(Deserialize)]
        struct BotInfo {
            #[serde(default)]
            username: Option<String>,
        }
        let info: BotInfo = self.get_json("getMe", &[])?;
        Ok(info.username)
    }

    /// Long-poll for updates. `timeout_secs` bounds a single request.
    pub fn get_updates(&self, offset: i64, timeout_secs: u64) -> Result<Vec<Update>, ApiError> {
        let body = serde_json::json!({
            "offset": offset,
            "timeout": timeout_secs,
            "allowed_updates": ["message"],
        });
        self.post_json("getUpdates", &body)
    }

    pub fn send_message(&self, chat_id: i64, text: &str) -> Result<i64, ApiError> {
        let body = serde_json::json!({
            "chat_id": chat_id,
            "text": text,
            "parse_mode": "HTML",
            "disable_web_page_preview": true,
        });
        let resp: serde_json::Value = self.post_json("sendMessage", &body)?;
        resp.get("message_id")
            .and_then(serde_json::Value::as_i64)
            .ok_or_else(|| ApiError {
                status: None,
                description: "sendMessage: no message_id".to_string(),
            })
    }

    pub fn edit_message(&self, chat_id: i64, message_id: i64, text: &str) -> Result<(), ApiError> {
        let body = serde_json::json!({
            "chat_id": chat_id,
            "message_id": message_id,
            "text": text,
            "parse_mode": "HTML",
            "disable_web_page_preview": true,
        });
        let _: serde_json::Value = self.post_json("editMessageText", &body)?;
        Ok(())
    }

    pub fn send_chat_action(&self, chat_id: i64, action: &str) -> Result<(), ApiError> {
        let body = serde_json::json!({ "chat_id": chat_id, "action": action });
        let _: serde_json::Value = self.post_json("sendChatAction", &body)?;
        Ok(())
    }

    pub fn get_file_path(&self, file_id: &str) -> Result<String, ApiError> {
        #[derive(Deserialize)]
        struct FileInfo {
            file_path: String,
        }
        let info: FileInfo = self.get_json("getFile", &[("file_id", file_id.to_string())])?;
        Ok(info.file_path)
    }

    /// Download `file_id` into `dir`, returning the local path. Both the
    /// optional `prefix` and server-reported `file_path` basename are
    /// sanitized before joining so a hostile path cannot escape `dir`.
    pub fn download_file(
        &self,
        file_id: &str,
        prefix: Option<&str>,
        dir: &Path,
    ) -> Result<PathBuf, String> {
        let file_path = self.get_file_path(file_id).map_err(|e| e.to_string())?;
        let name = Path::new(&file_path)
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty() && *n != "." && *n != "..")
            .ok_or_else(|| format!("bad file_path '{file_path}'"))?;
        let safe_prefix: String = prefix
            .unwrap_or("")
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        let file_name = if safe_prefix.is_empty() {
            name.to_string()
        } else {
            format!("{safe_prefix}_{name}")
        };
        std::fs::create_dir_all(dir).map_err(|e| format!("mkdir: {e}"))?;
        let dest = dir.join(file_name);
        let url = format!("https://api.telegram.org/file/bot{}/{}", self.token, file_path);
        let mut resp = self
            .agent
            .get(&url)
            .call()
            .map_err(|e| self.redact(&format!("download transport: {e}")))?;
        let status = resp.status().as_u16();
        if status >= 400 {
            return Err(format!("download failed: HTTP {status}"));
        }
        let mut bytes = Vec::new();
        resp.body_mut()
            .as_reader()
            .read_to_end(&mut bytes)
            .map_err(|e| self.redact(&format!("download read: {e}")))?;
        std::fs::write(&dest, bytes).map_err(|e| format!("download write: {e}"))?;
        Ok(dest)
    }
}

/// Strip optional userinfo from a proxy URL before logging.
fn mask_proxy_url(url: &str) -> String {
    if let Some((scheme, rest)) = url.split_once("://")
        && let Some((_creds, host)) = rest.rsplit_once('@')
    {
        return format!("{scheme}://{host}");
    }
    url.to_string()
}

fn normalize_proxy_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.contains("://") {
        Some(trimmed.to_string())
    } else {
        Some(format!("http://{trimmed}"))
    }
}

/// Parse Windows `HKCU\...\Internet Settings\ProxyServer` syntax:
/// either a single `host:port` value or semicolon-separated `scheme=host:port`.
#[cfg_attr(not(windows), allow(dead_code))]
fn parse_windows_proxy_server(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if !trimmed.contains('=') {
        return normalize_proxy_url(trimmed);
    }
    let mut http_fallback: Option<&str> = None;
    for part in trimmed.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        if let Some((scheme, addr)) = part.split_once('=') {
            let s = scheme.trim().to_ascii_lowercase();
            let a = addr.trim();
            if a.is_empty() {
                continue;
            }
            if s == "https" {
                return normalize_proxy_url(a);
            }
            if s == "http" && http_fallback.is_none() {
                http_fallback = Some(a);
            }
        }
    }
    http_fallback.and_then(normalize_proxy_url)
}

#[cfg(windows)]
fn read_windows_system_proxy() -> Option<String> {
    use std::ffi::c_void;
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
    };

    let subkey: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let enable_name: Vec<u16> = "ProxyEnable"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut enabled: u32 = 0;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            enable_name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut enabled as *mut u32).cast::<c_void>(),
            &mut size,
        )
    };
    if rc != 0 || enabled == 0 {
        return None;
    }

    let server_name: Vec<u16> = "ProxyServer"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut buf = vec![0u16; 512];
    let mut byte_len: u32 = (buf.len() * std::mem::size_of::<u16>()) as u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            server_name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast::<c_void>(),
            &mut byte_len,
        )
    };
    if rc != 0 || byte_len == 0 {
        return None;
    }
    let units = (byte_len as usize / 2).min(buf.len());
    let end = buf[..units]
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(units);
    let raw = String::from_utf16_lossy(&buf[..end]);
    parse_windows_proxy_server(&raw)
}

#[cfg(not(windows))]
fn read_windows_system_proxy() -> Option<String> {
    None
}

fn resolve_proxy(explicit: &str) -> (Option<ureq::Proxy>, Option<String>) {
    if let Some(url) = normalize_proxy_url(explicit)
        && let Ok(proxy) = ureq::Proxy::new(&url)
    {
        return (Some(proxy), Some(format!("{} (config)", mask_proxy_url(&url))));
    }
    if let Some(proxy) = ureq::Proxy::try_from_env() {
        return (Some(proxy), Some("env".to_string()));
    }
    if let Some(url) = read_windows_system_proxy()
        && let Ok(proxy) = ureq::Proxy::new(&url)
    {
        return (Some(proxy), Some(format!("{} (system)", mask_proxy_url(&url))));
    }
    (None, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_windows_proxy_formats() {
        assert_eq!(
            parse_windows_proxy_server("127.0.0.1:10809").as_deref(),
            Some("http://127.0.0.1:10809")
        );
        assert_eq!(
            parse_windows_proxy_server("http://127.0.0.1:7890").as_deref(),
            Some("http://127.0.0.1:7890")
        );
        assert_eq!(
            parse_windows_proxy_server("http=127.0.0.1:10808;https=127.0.0.1:10809").as_deref(),
            Some("http://127.0.0.1:10809")
        );
        assert_eq!(
            parse_windows_proxy_server("http=127.0.0.1:10808").as_deref(),
            Some("http://127.0.0.1:10808")
        );
        assert_eq!(parse_windows_proxy_server("   "), None);
    }

    #[test]
    fn masks_proxy_credentials() {
        assert_eq!(
            mask_proxy_url("http://user:pass@127.0.0.1:10809"),
            "http://127.0.0.1:10809"
        );
        assert_eq!(
            mask_proxy_url("http://127.0.0.1:10809"),
            "http://127.0.0.1:10809"
        );
    }

    #[test]
    fn redacts_token_from_errors() {
        let client = TelegramClient::new("123456:SECRET_TOKEN".to_string());
        let raw = "transport error for https://api.telegram.org/bot123456:SECRET_TOKEN/getUpdates";
        let redacted = client.redact(raw);
        assert!(!redacted.contains("SECRET_TOKEN"));
        assert!(redacted.contains("<REDACTED>"));
    }

    #[test]
    fn classifies_edit_errors() {
        let not_mod = ApiError {
            status: Some(400),
            description: "Bad Request: message is not modified".into(),
        };
        assert!(not_mod.is_not_modified());
        assert!(!not_mod.is_message_missing());

        let missing = ApiError {
            status: Some(400),
            description: "Bad Request: message to edit not found".into(),
        };
        assert!(missing.is_message_missing());

        let limited = ApiError {
            status: Some(429),
            description: "Too Many Requests: retry after 5".into(),
        };
        assert!(limited.is_rate_limited());
    }
}
