//! Claude API call (WinHTTP, so the system proxy settings are used) and response parsing.
use serde_json::{json, Value};

#[derive(Clone, Debug)]
pub struct Suggestion {
    pub label: String,
    pub text: String,
}

#[derive(Debug)]
pub enum ApiResult {
    Ok(Vec<Suggestion>),
    Err(String),
}

const SYSTEM_PROMPT: &str = r#"You rewrite chat messages (Teams, Slack, email, comments) so they are more polite, clear and constructive, while keeping the writer's intent.

Rules:
- Reply in the SAME language as the original message (Vietnamese stays Vietnamese with correct diacritics and suitable pronouns like anh/chị/em/bạn if the original implies them; English stays English; mixed stays mixed).
- Keep the original meaning, facts, requests, names, numbers, links, @mentions, code and emoji intent. Do not invent new information or promises.
- Remove rudeness, blame, sarcasm and harsh commands; soften without becoming vague. Keep it about as short as a chat message should be.
- Each suggestion must be ready to send as-is: no quotes, no explanations, no placeholders.
- Give each suggestion a very short label (2-4 words, in the message's language) describing its style, e.g. "Lịch sự, ngắn gọn"."#;

pub fn tone_text(tone: &str) -> &'static str {
    match tone {
        "formal" => "formal and respectful, suitable for managers, clients or partners",
        "casual-kind" => "casual but kind and warm, suitable for close teammates",
        _ => "friendly and professional, like a considerate colleague",
    }
}

pub fn uses_fallback(model: &str) -> bool {
    model == "claude-opus-5-5" || model == "claude-sonnet-5-5"
}

pub fn build_body(model: &str, tone: &str, count: u32, app: &str, text: &str, with_fallback: bool) -> Value {
    let count = count.clamp(1, 5);
    let user = format!(
        "Preferred overall tone: {}.\nWrite exactly {} different suggestions, from the closest to the original wording to the most polished.\nWhere this will be posted: {}\n\nOriginal message:\n<message>\n{}\n</message>",
        tone_text(tone), count, app, text
    );
    let mut body = json!({
        "model": model,
        "max_tokens": 4000,
        "system": SYSTEM_PROMPT,
        "output_config": {
            "effort": "low",
            "format": {
                "type": "json_schema",
                "schema": {
                    "type": "object",
                    "properties": {
                        "suggestions": {
                            "type": "array",
                            "items": {
                                "type": "object",
                                "properties": { "label": {"type": "string"}, "text": {"type": "string"} },
                                "required": ["label", "text"],
                                "additionalProperties": false
                            }
                        }
                    },
                    "required": ["suggestions"],
                    "additionalProperties": false
                }
            }
        },
        "messages": [ { "role": "user", "content": user } ]
    });
    if with_fallback {
        body["fallbacks"] = json!("default");
    }
    body
}

pub enum Parsed {
    Done(ApiResult),
    RetryWithoutFallback,
}

pub fn parse_response(status: u32, raw: &str, used_fallback: bool) -> Parsed {
    if status != 200 {
        if used_fallback && status == 400 && raw.to_lowercase().contains("fallback") {
            return Parsed::RetryWithoutFallback;
        }
        let msg = match status {
            401 => "API key không hợp lệ. Mở Cài đặt để kiểm tra lại.".to_string(),
            429 => "Đang bị giới hạn tốc độ (429). Thử lại sau vài giây.".to_string(),
            529 | 503 => "Claude đang quá tải, thử lại sau ít phút.".to_string(),
            _ => {
                let detail = serde_json::from_str::<Value>(raw)
                    .ok()
                    .and_then(|v| v["error"]["message"].as_str().map(String::from))
                    .unwrap_or_else(|| raw.chars().take(300).collect());
                format!("Lỗi API ({}): {}", status, detail)
            }
        };
        return Parsed::Done(ApiResult::Err(msg));
    }
    let v: Value = match serde_json::from_str(raw) {
        Ok(v) => v,
        Err(_) => return Parsed::Done(ApiResult::Err("Phản hồi không đúng định dạng, thử lại nhé.".into())),
    };
    if v["stop_reason"] == "refusal" {
        return Parsed::Done(ApiResult::Err("Claude từ chối viết lại đoạn này.".into()));
    }
    let text = v["content"]
        .as_array()
        .and_then(|a| a.iter().find(|b| b["type"] == "text"))
        .and_then(|b| b["text"].as_str());
    let Some(text) = text else {
        return Parsed::Done(ApiResult::Err("Không nhận được gợi ý nào.".into()));
    };
    let inner: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(_) => return Parsed::Done(ApiResult::Err("Phản hồi không đúng định dạng, thử lại nhé.".into())),
    };
    let list: Vec<Suggestion> = inner["suggestions"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|s| {
                    let t = s["text"].as_str()?.trim().to_string();
                    if t.is_empty() {
                        return None;
                    }
                    Some(Suggestion { label: s["label"].as_str().unwrap_or("").trim().to_string(), text: t })
                })
                .collect()
        })
        .unwrap_or_default();
    if list.is_empty() {
        Parsed::Done(ApiResult::Err("Không nhận được gợi ý nào.".into()))
    } else {
        Parsed::Done(ApiResult::Ok(list))
    }
}

/// Blocking call, run it on a worker thread.
pub fn suggest(api_key: &str, model: &str, tone: &str, count: u32, app: &str, text: &str) -> ApiResult {
    if api_key.trim().is_empty() {
        return ApiResult::Err("NO_KEY".into());
    }
    let mut fb = uses_fallback(model);
    loop {
        let body = build_body(model, tone, count, app, text, fb).to_string();
        let mut headers = format!(
            "Content-Type: application/json\r\nx-api-key: {}\r\nanthropic-version: 2026-10-21\r\n",
            api_key.trim()
        );
        if fb {
            headers.push_str("anthropic-beta: server-side-fallback-2026-07-01\r\n");
        }
        let (status, raw) = match http_post("api.anthropic.com", "/v1/messages", &headers, body.as_bytes()) {
            Ok(r) => r,
            Err(e) => return ApiResult::Err(format!("Không kết nối được tới Claude ({}). Kiểm tra mạng/proxy.", e)),
        };
        match parse_response(status, &raw, fb) {
            Parsed::Done(r) => return r,
            Parsed::RetryWithoutFallback => fb = false,
        }
    }
}

#[cfg(windows)]
fn http_post(host: &str, path: &str, headers: &str, body: &[u8]) -> Result<(u32, String), String> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::Networking::WinHttp::*;
    use crate::util::w;
    const ACCESS_AUTOMATIC_PROXY: u32 = 4;
    const ACCESS_DEFAULT_PROXY: u32 = 0;
    const FLAG_SECURE: u32 = 0x0080_0000;
    const QUERY_STATUS_CODE: u32 = 19;
    const QUERY_FLAG_NUMBER: u32 = 0x2000_0000;

    struct H(*mut core::ffi::c_void);
    impl Drop for H {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { WinHttpCloseHandle(self.0) };
            }
        }
    }
    let err = |what: &str| format!("{} lỗi {}", what, unsafe { GetLastError() });
    unsafe {
        let ua = w("PoliteSentence/1.0");
        let mut s = H(WinHttpOpen(ua.as_ptr(), ACCESS_AUTOMATIC_PROXY, null(), null(), 0));
        if s.0.is_null() {
            s = H(WinHttpOpen(ua.as_ptr(), ACCESS_DEFAULT_PROXY, null(), null(), 0));
        }
        if s.0.is_null() {
            return Err(err("WinHttpOpen"));
        }
        WinHttpSetTimeouts(s.0, 15000, 15000, 30000, 120000);
        let c = H(WinHttpConnect(s.0, w(host).as_ptr(), 443, 0));
        if c.0.is_null() {
            return Err(err("WinHttpConnect"));
        }
        let r = H(WinHttpOpenRequest(c.0, w("POST").as_ptr(), w(path).as_ptr(), null(), null(), null(), FLAG_SECURE));
        if r.0.is_null() {
            return Err(err("WinHttpOpenRequest"));
        }
        let hw: Vec<u16> = headers.encode_utf16().collect();
        if WinHttpSendRequest(r.0, hw.as_ptr(), hw.len() as u32, body.as_ptr() as _, body.len() as u32, body.len() as u32, 0) == 0 {
            return Err(err("WinHttpSendRequest"));
        }
        if WinHttpReceiveResponse(r.0, null_mut()) == 0 {
            return Err(err("WinHttpReceiveResponse"));
        }
        let mut status: u32 = 0;
        let mut size: u32 = 4;
        WinHttpQueryHeaders(r.0, QUERY_STATUS_CODE | QUERY_FLAG_NUMBER, null(), &mut status as *mut u32 as _, &mut size, null_mut());
        let mut out = Vec::new();
        let mut buf = vec![0u8; 16384];
        loop {
            let mut read: u32 = 0;
            if WinHttpReadData(r.0, buf.as_mut_ptr() as _, buf.len() as u32, &mut read) == 0 {
                return Err(err("WinHttpReadData"));
            }
            if read == 0 {
                break;
            }
            out.extend_from_slice(&buf[..read as usize]);
        }
        Ok((status, String::from_utf8_lossy(&out).into_owned()))
    }
}

#[cfg(not(windows))]
fn http_post(_: &str, _: &str, _: &str, _: &[u8]) -> Result<(u32, String), String> {
    Err("only on Windows".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn body_shape() {
        let b = build_body("claude-opus-5-5", "formal", 9, "ms-teams", "gửi file đi", true);
        assert_eq!(b["fallbacks"], "default");
        assert_eq!(b["output_config"]["effort"], "low");
        assert!(b["messages"][0]["content"].as_str().unwrap().contains("exactly 5 different"));
        let b2 = build_body("claude-haiku-5-5", "x", 3, "a", "b", false);
        assert!(b2.get("fallbacks").is_none());
    }
    #[test]
    fn parse_ok() {
        let inner = r#"{"suggestions":[{"label":"Lịch sự","text":"Anh ơi, em gửi lại file nhé."},{"label":"x","text":"  "}]}"#;
        let raw = json!({"stop_reason":"end_turn","content":[{"type":"thinking","thinking":""},{"type":"text","text":inner}]}).to_string();
        match parse_response(200, &raw, true) {
            Parsed::Done(ApiResult::Ok(v)) => { assert_eq!(v.len(), 1); assert_eq!(v[0].label, "Lịch sự"); }
            _ => panic!(),
        }
    }
    #[test]
    fn parse_errors() {
        assert!(matches!(parse_response(400, r#"{"error":{"message":"fallbacks not allowed"}}"#, true), Parsed::RetryWithoutFallback));
        assert!(matches!(parse_response(401, "", false), Parsed::Done(ApiResult::Err(_))));
        match parse_response(400, r#"{"type":"error","error":{"type":"invalid_request_error","message":"bad"}}"#, false) {
            Parsed::Done(ApiResult::Err(m)) => assert!(m.contains("bad")),
            _ => panic!(),
        }
        assert!(matches!(parse_response(200, r#"{"stop_reason":"refusal","content":[]}"#, false), Parsed::Done(ApiResult::Err(_))));
    }
}
