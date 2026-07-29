use base64::{engine::general_purpose, Engine};
use serde_json::{json, Value};

use crate::config::Config;

pub async fn transcribe(
    config: &Config,
    client: &reqwest::Client,
    wav_bytes: &[u8],
) -> anyhow::Result<String> {
    let audio_b64 = general_purpose::STANDARD.encode(wav_bytes);

    let mut prompt_text = config.prompt.system.clone();
    if !config.vocabulary.is_empty() {
        prompt_text.push_str(&format!(
            "\n\n以下是可能出現的專有名詞，請優先使用這些拼法：{}",
            config.vocabulary.join("、")
        ));
    }

    let body = json!({
        "contents": [{
            "parts": [
                { "text": prompt_text },
                { "inline_data": { "mime_type": "audio/wav", "data": audio_b64 } }
            ]
        }]
    });

    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent?key={}",
        config.model, config.api_key
    );

    let mut last_err = anyhow::anyhow!("未知錯誤");

    for attempt in 1u64..=3 {
        // Wrap entire HTTP call in retry so network errors are also retried
        let result = async {
            let r = client.post(&url).json(&body).send().await?;
            r.json::<Value>().await
        }
        .await;

        let resp = match result {
            Ok(v) => v,
            Err(e) => {
                last_err = anyhow::anyhow!("網路錯誤: {}", e);
                if attempt < 3 {
                    eprintln!("網路錯誤，{} 秒後重試...", attempt);
                    tokio::time::sleep(std::time::Duration::from_secs(attempt)).await;
                }
                continue;
            }
        };

        if let Some(text) = resp["candidates"][0]["content"]["parts"][0]["text"].as_str() {
            // Strip control characters to prevent newlines being interpreted as
            // shell commands when pasted into a terminal window
            let safe = text
                .chars()
                .map(|c| if c.is_control() && c != '\t' { ' ' } else { c })
                .collect::<String>();
            return Ok(safe.trim().to_string());
        }

        let code = resp["error"]["code"].as_u64().unwrap_or(0);
        let msg = resp["error"]["message"]
            .as_str()
            .unwrap_or("未知")
            .to_string();

        if code == 503 && attempt < 3 {
            eprintln!("Gemini 暫時過載，{} 秒後重試...", attempt);
            tokio::time::sleep(std::time::Duration::from_secs(attempt)).await;
            last_err = anyhow::anyhow!("503 過載: {}", msg);
            continue;
        }

        return Err(anyhow::anyhow!("API 錯誤 {}: {}", code, msg));
    }

    Err(last_err)
}
