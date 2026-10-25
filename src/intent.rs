use anyhow::anyhow;
use base64::{engine::general_purpose, Engine};
use serde_json::{json, Value};

use crate::config::Config;

#[derive(Debug)]
pub struct ActionCommand {
    pub action: String,
    pub query: Option<String>,
    pub app: Option<String>,
    pub url: Option<String>,
}

#[derive(Debug)]
pub enum IntentResult {
    Text(String),
    Action(ActionCommand),
}

const JARVIS_PROMPT: &str = "\
你是一個語音助理。聆聽音訊，判斷意圖，只回傳 JSON，不加任何說明或 markdown。

【強制文字模式（最高優先）】
如果說話開頭含有「幫我輸入」「語音輸入」「記下」「輸入」等明確要求輸入文字的詞，\
強制選 text，並將 content 中的這個前綴詞移除後回傳。
範例：「語音輸入：打開設定之後你會看到面板」→ {\"type\":\"text\",\"content\":\"打開設定之後你會看到面板\"}

【判斷規則】
- action：整句話是一道直接命令，且有明確的外部目標（App 名稱 / 搜尋主題 / 網址）
- text：敘述、說明、提問、或句子中含命令詞但整句不是命令
- 若無法確定，一律選 text

【action 範例】
「幫我查今天新竹的天氣」→ {\"type\":\"action\",\"action\":\"search_web\",\"query\":\"新竹天氣\"}
「打開 Slack」→ {\"type\":\"action\",\"action\":\"open_app\",\"app\":\"Slack\"}
「幫我開一下備忘錄」→ {\"type\":\"action\",\"action\":\"open_app\",\"app\":\"Notes\"}

【text 範例（含命令詞但非命令，勿誤判）】
「打開這個功能之後你會看到設定面板」→ {\"type\":\"text\",\"content\":\"打開這個功能之後你會看到設定面板\"}
「我需要查詢一下這個問題的解法」→ {\"type\":\"text\",\"content\":\"我需要查詢一下這個問題的解法\"}
「我想搜尋一個好的解決方案給你參考」→ {\"type\":\"text\",\"content\":\"我想搜尋一個好的解決方案給你參考\"}

【支援的格式】
{\"type\":\"action\",\"action\":\"search_web\",\"query\":\"搜尋關鍵字\"}
{\"type\":\"action\",\"action\":\"open_app\",\"app\":\"應用程式英文名稱\"}
{\"type\":\"action\",\"action\":\"open_url\",\"url\":\"https://...\"}
{\"type\":\"text\",\"content\":\"轉錄文字\"}

【中文→英文 App 對應】
備忘錄=Notes、行事曆=Calendar、訊息=Messages、照片=Photos、\
設定=System Settings、音樂=Music、地圖=Maps、通訊錄=Contacts

只回傳一行 JSON。";

pub async fn process(
    config: &Config,
    client: &reqwest::Client,
    wav_bytes: &[u8],
) -> anyhow::Result<IntentResult> {
    let audio_b64 = general_purpose::STANDARD.encode(wav_bytes);

    let mut prompt = JARVIS_PROMPT.to_string();
    if !config.vocabulary.is_empty() {
        prompt.push_str(&format!(
            "\n\n以下是可能出現的專有名詞，請優先使用這些拼法：{}",
            config.vocabulary.join("、")
        ));
    }

    let body = json!({
        "contents": [{
            "parts": [
                { "text": prompt },
                { "inline_data": { "mime_type": "audio/wav", "data": audio_b64 } }
            ]
        }]
    });

    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent?key={}",
        config.model, config.api_key
    );

    let mut last_err = anyhow!("未知錯誤");

    for attempt in 1u64..=3 {
        let result = async {
            let r = client.post(&url).json(&body).send().await?;
            r.json::<Value>().await
        }
        .await;

        let resp = match result {
            Ok(v) => v,
            Err(e) => {
                last_err = anyhow!("網路錯誤: {}", e);
                if attempt < 3 {
                    eprintln!("網路錯誤，{} 秒後重試...", attempt);
                    tokio::time::sleep(std::time::Duration::from_secs(attempt)).await;
                }
                continue;
            }
        };

        let Some(raw) = resp["candidates"][0]["content"]["parts"][0]["text"].as_str() else {
            let code = resp["error"]["code"].as_u64().unwrap_or(0);
            let msg = resp["error"]["message"]
                .as_str()
                .unwrap_or("未知")
                .to_string();
            if code == 503 && attempt < 3 {
                eprintln!("Gemini 暫時過載，{} 秒後重試...", attempt);
                tokio::time::sleep(std::time::Duration::from_secs(attempt)).await;
                last_err = anyhow!("503 過載: {}", msg);
                continue;
            }
            return Err(anyhow!("API 錯誤 {}: {}", code, msg));
        };

        return Ok(parse_intent(raw));
    }

    Err(last_err)
}

fn parse_intent(raw: &str) -> IntentResult {
    // Strip markdown code fences Gemini sometimes adds
    let cleaned = raw
        .trim()
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();

    let Ok(v): Result<Value, _> = serde_json::from_str(cleaned) else {
        return IntentResult::Text(cleaned.to_string());
    };

    match v["type"].as_str() {
        Some("action") => {
            let action = v["action"].as_str().unwrap_or("").to_string();
            let query = v["query"].as_str().map(String::from);
            let app = v["app"].as_str().map(String::from);
            let url = v["url"].as_str().map(String::from);
            IntentResult::Action(ActionCommand {
                action,
                query,
                app,
                url,
            })
        }
        Some("text") => {
            let content = v["content"].as_str().unwrap_or("").to_string();
            IntentResult::Text(content)
        }
        _ => IntentResult::Text(cleaned.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(r: IntentResult) -> String {
        match r {
            IntentResult::Text(t) => t,
            IntentResult::Action(a) => panic!("expected text, got {a:?}"),
        }
    }

    fn action(r: IntentResult) -> ActionCommand {
        match r {
            IntentResult::Action(a) => a,
            IntentResult::Text(t) => panic!("expected action, got {t:?}"),
        }
    }

    #[test]
    fn parses_text_intent() {
        assert_eq!(
            text(parse_intent(r#"{"type":"text","content":"打開設定之後你會看到面板"}"#)),
            "打開設定之後你會看到面板"
        );
    }

    #[test]
    fn parses_search_action() {
        let a = action(parse_intent(
            r#"{"type":"action","action":"search_web","query":"新竹天氣"}"#,
        ));
        assert_eq!(a.action, "search_web");
        assert_eq!(a.query.as_deref(), Some("新竹天氣"));
        assert_eq!(a.app, None);
        assert_eq!(a.url, None);
    }

    #[test]
    fn parses_open_app_and_url_actions() {
        let a = action(parse_intent(r#"{"type":"action","action":"open_app","app":"Slack"}"#));
        assert_eq!(a.app.as_deref(), Some("Slack"));
        let a = action(parse_intent(
            r#"{"type":"action","action":"open_url","url":"https://example.com"}"#,
        ));
        assert_eq!(a.url.as_deref(), Some("https://example.com"));
    }

    #[test]
    fn strips_markdown_code_fences() {
        let raw = "```json\n{\"type\":\"action\",\"action\":\"open_app\",\"app\":\"Notes\"}\n```";
        assert_eq!(action(parse_intent(raw)).app.as_deref(), Some("Notes"));
    }

    #[test]
    fn non_json_falls_back_to_trimmed_text() {
        assert_eq!(text(parse_intent("  只是一段文字  ")), "只是一段文字");
    }

    #[test]
    fn unknown_type_falls_back_to_raw_text() {
        let raw = r#"{"type":"other","content":"x"}"#;
        assert_eq!(text(parse_intent(raw)), raw);
    }

    #[test]
    fn text_without_content_is_empty() {
        assert_eq!(text(parse_intent(r#"{"type":"text"}"#)), "");
    }
}
