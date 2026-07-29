use crate::intent::ActionCommand;

pub fn run(cmd: &ActionCommand) -> anyhow::Result<String> {
    match cmd.action.as_str() {
        "search_web" => {
            let query = cmd.query.as_deref().unwrap_or("");
            let encoded = percent_encode(query);
            // URL is self-constructed with a known scheme — safe to open directly
            let url = format!("https://www.google.com/search?q={}", encoded);
            spawn_open(&["--", &url])?;
            Ok(format!("搜尋：{}", query))
        }
        "open_app" => {
            let app = cmd.app.as_deref().unwrap_or("");
            // Reject names that start with `-` or contain path separators to prevent
            // flag injection into `open -a`
            if app.starts_with('-') || app.contains('/') || app.contains('\0') {
                return Err(anyhow::anyhow!("無效的 App 名稱：{}", app));
            }
            spawn_open(&["-a", "--", app])?;
            Ok(format!("開啟 {}", app))
        }
        "open_url" => {
            let url = cmd.url.as_deref().unwrap_or("");
            // Only allow http(s) to prevent file:// or custom-scheme abuse
            if !url.starts_with("https://") && !url.starts_with("http://") {
                return Err(anyhow::anyhow!("不允許的 URL scheme：{}", url));
            }
            spawn_open(&["--", url])?;
            Ok(format!("開啟 {}", url))
        }
        other => Err(anyhow::anyhow!("未知 action: {}", other)),
    }
}

fn spawn_open(args: &[&str]) -> anyhow::Result<()> {
    std::process::Command::new("open").args(args).spawn()?;
    Ok(())
}

/// Percent-encode a string for use in a URL query parameter.
/// Spaces become `+`; all other non-unreserved bytes are `%XX`.
fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            _ => {
                out.push('%');
                out.push(
                    char::from_digit((b >> 4) as u32, 16)
                        .unwrap()
                        .to_ascii_uppercase(),
                );
                out.push(
                    char::from_digit((b & 0xf) as u32, 16)
                        .unwrap()
                        .to_ascii_uppercase(),
                );
            }
        }
    }
    out
}
