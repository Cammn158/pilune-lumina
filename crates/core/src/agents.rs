//! Xác định công cụ và tên hiển thị của agent từ định danh và tên model.

use crate::data::{Agent, AgentState, Tool, Unix};

impl Agent {
    /// Lượt build hoặc nạp firmware, đi chung đường với agent để hiện và báo giống nhau.
    pub fn is_build(&self) -> bool {
        self.id.starts_with("build:")
    }
}

/// Agent đang làm gì, một dòng ngắn cho thanh, ví dụ `Sửa bar.rs · 3 phút`.
pub fn status_line(a: &Agent, now: Unix) -> String {
    let what = match a.state {
        AgentState::WaitingInput => crate::t!("đang hỏi bạn", "needs input"),
        AgentState::WaitingCommand => crate::t!("chờ bạn duyệt", "needs approval"),
        AgentState::Running if a.step.is_empty() => crate::t!("đang chạy", "running"),
        AgentState::Running => a.step.as_str(),
        AgentState::Done => crate::t!("đã xong", "finished"),
        AgentState::Failed => crate::t!("bị lỗi", "failed"),
    };
    let minutes = now.saturating_sub(a.since) / 60;
    match minutes {
        ..=0 => what.to_owned(),
        1..=59 => crate::tf!("{what} · {minutes} phút", "{what} · {minutes} min"),
        _ => crate::tf!("{what} · {} giờ", "{what} · {} hr", minutes / 60),
    }
}

/// Agent đã chạy bao lâu, ví dụ `chạy 12 phút`.
pub fn spent(secs: Unix) -> String {
    match (secs / 3600, secs / 60 % 60) {
        (0, 0) => crate::tf!("chạy {secs} giây", "ran {secs} sec"),
        (0, m) => crate::tf!("chạy {m} phút", "ran {m} min"),
        (h, 0) => crate::tf!("chạy {h} giờ", "ran {h} hr"),
        (h, m) => crate::tf!("chạy {h} giờ {m} phút", "ran {h} hr {m} min"),
    }
}

/// Đổi định danh nguồn và tên model thành công cụ + tên ngắn hiển thị trên giao diện.
/// Ví dụ: `("antigravity_2", "gemini-4-neon")` → `(Tool::Antigravity, "Neon")`.
pub fn display(instance: &str, model: &str) -> (Tool, String) {
    let inst = instance.rsplit_once(':').map_or(instance, |(_, s)| s).trim();
    let tool = tool_of(inst);
    let name = model_name(model).unwrap_or_else(|| default_name(tool, inst));
    (tool, name)
}

fn tool_of(inst: &str) -> Tool {
    let low = inst.to_ascii_lowercase();
    if low.starts_with("claude") {
        Tool::Claude
    } else if low.starts_with("codex") || low.starts_with("openai") {
        Tool::Codex
    } else if low.starts_with("antigravity") || low == "agy" {
        Tool::Antigravity
    } else if low.starts_with("opencode") {
        Tool::OpenCode
    } else {
        Tool::Other
    }
}

fn default_name(tool: Tool, inst: &str) -> String {
    match tool {
        Tool::Claude => "Claude".into(),
        Tool::Codex => "Codex".into(),
        Tool::Antigravity => "Antigravity".into(),
        Tool::OpenCode => "OpenCode".into(),
        Tool::Other => {
            if inst.is_empty() {
                "Agent".into()
            } else {
                capitalize(inst)
            }
        }
    }
}

fn model_name(raw: &str) -> Option<String> {
    let without_provider = raw.rsplit_once('/').map_or(raw, |(_, m)| m);
    let without_paren = without_provider.split('(').next().unwrap_or(without_provider);
    let clean = without_paren.split(':').next().unwrap_or(without_paren).trim();
    if clean.is_empty() {
        return None;
    }

    let tokens: Vec<&str> = clean.split(['-', '_', ' ']).filter(|t| !t.is_empty()).collect();
    const KNOWN: &[(&str, &str)] = &[
        ("neon", "Neon"),
        ("astra", "Astra"),
        ("helium", "Helium"),
        ("carbon", "Carbon"),
        ("hydrogen", "Hydrogen"),
        ("argon", "Argon"),
        ("opus", "Opus"),
        ("sonnet", "Sonnet"),
        ("haiku", "Haiku"),
        ("codex", "Codex"),
        ("flash", "Flash"),
    ];
    for &(needle, label) in KNOWN {
        if tokens.iter().any(|t| t.eq_ignore_ascii_case(needle)) {
            return Some(label.into());
        }
    }
    if let Some((_, inside)) = without_provider.split_once('(') {
        let paren_tokens = inside.split(['-', '_', ' ', ')']).filter(|t| !t.is_empty());
        for t in paren_tokens {
            if let Some(&(_, label)) = KNOWN.iter().find(|&&(needle, _)| t.eq_ignore_ascii_case(needle)) {
                return Some(label.into());
            }
        }
    }

    if let Some(rest) = clean.get(..3).filter(|p| p.eq_ignore_ascii_case("gpt")).map(|_| &clean[3..])
        && (rest.is_empty() || rest.starts_with(['-', ' ', '_']))
    {
        return Some(format!("GPT{rest}"));
    }
    if let Some(first) = tokens.first()
        && first.eq_ignore_ascii_case("gemini")
    {
        let meaningful: Vec<&str> = tokens[1..]
            .iter()
            .copied()
            .filter(|t| !is_version_or_tag(t))
            .collect();
        if let Some(&last) = meaningful.last() {
            if matches!(last.to_ascii_lowercase().as_str(), "pro" | "ultra" | "nano" | "lite") {
                return Some(format!("Gemini {}", capitalize(last)));
            }
            return Some(capitalize(last));
        }
        return Some("Gemini".into());
    }

    Some(capitalize(clean))
}

fn is_version_or_tag(s: &str) -> bool {
    let low = s.to_ascii_lowercase();
    matches!(low.as_str(), "preview" | "latest" | "exp" | "beta" | "thinking")
        || s.bytes().all(|b| b.is_ascii_digit() || b == b'.' || b == b'v' || b == b'V')
}

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => format!("{}{}", c.to_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

pub fn token_label(used: u64, limit: Option<u64>) -> String {
    let number = |n: u64| crate::fmt::group_thousands(&n.to_string());
    match limit {
        Some(n) => crate::tf!("{} trên {} token", "{} of {} tokens", number(used), number(n)),
        None => crate::tf!("{} token", "{} tokens", number(used)),
    }
}
