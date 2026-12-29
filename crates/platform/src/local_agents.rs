//! Agent đang chạy trên máy, đọc thẳng từ file phiên của Claude Code, Codex và Antigravity. Chỉ đọc, không cần cài hook.

use crate::tokens::parse_iso_unix;
use pilune_core::{
    agents::display,
    data::{Agent, AgentState, Tool, Unix},
    t, tf,
};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::{
    collections::HashMap,
    env, fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// Phiên im lâu hơn mức này thì coi như đã rời đi. Lệnh của Claude Code chạy tối đa 10 phút.
const QUIET_SECS: i64 = 15 * 60;
/// Phiên đã xong còn hiện ở mục "Vừa xong" trong 30 phút.
const RECENT_SECS: i64 = 30 * 60;
const TAIL: u64 = 256 * 1024;
/// Một kết quả công cụ có thể dài hơn cả đoạn đuôi, khi đó đọc lại một đoạn lớn hơn.
const TAIL_MAX: u64 = 4 * 1024 * 1024;
const HEAD_MAX: u64 = 1024 * 1024;
const STEP_CHARS: usize = 80;

type Stamp = (SystemTime, u64);

#[derive(Default)]
pub(crate) struct Local {
    home: PathBuf,
    seen: HashMap<PathBuf, (Stamp, Option<Agent>)>,
}

impl Local {
    pub fn new() -> Option<Self> {
        Some(Self { home: env::home_dir()?, seen: HashMap::new() })
    }

    pub fn read(&mut self, now: Unix) -> Vec<Agent> {
        let mut files: Vec<(Tool, PathBuf)> = Vec::new();
        let claude = env::var_os("CLAUDE_CONFIG_DIR").map_or_else(|| self.home.join(".claude"), PathBuf::from);
        for dir in children(&claude.join("projects")) {
            files.extend(with_ext(&dir, "jsonl").map(|p| (Tool::Claude, p)));
        }
        let codex = env::var_os("CODEX_HOME").map_or_else(|| self.home.join(".codex"), PathBuf::from);
        for year in children(&codex.join("sessions")) {
            for day in children(&year).iter().flat_map(|month| children(month)) {
                files.extend(with_ext(&day, "jsonl").map(|p| (Tool::Codex, p)));
            }
        }
        let agy = self.home.join(".gemini/antigravity");
        files.extend(with_ext(&agy.join("conversations"), "db").map(|p| (Tool::Antigravity, p)));

        let mut seen = HashMap::new();
        let mut out = Vec::new();
        for (tool, path) in files {
            let Some(stamp) = stamp(&path, tool) else { continue };
            let quiet = now.saturating_sub(unix(stamp.0));
            if quiet > RECENT_SECS {
                continue;
            }
            let old = self.seen.remove(&path);
            // Antigravity: bước cuối đã xong thì chỉ biết là xong hẳn khi file im thêm một lúc.
            let settled = tool != Tool::Antigravity || quiet > 60;
            let agent = match old {
                Some((s, a)) if s == stamp && settled => a,
                old => {
                    let next = match tool {
                        Tool::Claude => claude_agent(&path, unix(stamp.0)),
                        Tool::Codex => codex_agent(&path, unix(stamp.0)),
                        _ => antigravity_agent(&agy, &path, unix(stamp.0), quiet),
                    };
                    // Giữ mốc bắt đầu khi trạng thái chưa đổi, và giữ bản cũ khi file đang bị ghi dở.
                    match (next, old.and_then(|o| o.1)) {
                        (Some(mut n), Some(o)) if n.state == o.state && n.state == AgentState::Running && tool == Tool::Antigravity => {
                            n.since = o.since;
                            Some(n)
                        }
                        (None, o) => o,
                        (n, _) => n,
                    }
                }
            };
            if let Some(a) = &agent
                && (matches!(a.state, AgentState::Done | AgentState::Failed) || quiet <= QUIET_SECS)
            {
                out.push(a.clone());
            }
            seen.insert(path, (stamp, agent));
        }
        self.seen = seen;
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }
}

/// Link mở đúng tab của phiên trong VS Code. Chỉ có với phiên Claude Code chạy trong VS Code,
/// phiên chạy trong cửa sổ lệnh mà mở kiểu này thì thành hai bản của cùng một phiên.
pub(crate) fn link(id: &str) -> Option<String> {
    let session = id.strip_prefix("claude:")?;
    if session.len() != 36 || !session.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
        return None;
    }
    let root = env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from).or_else(|| Some(env::home_dir()?.join(".claude")))?;
    let path = children(&root.join("projects")).into_iter().map(|d| d.join(format!("{session}.jsonl"))).find(|p| p.is_file())?;
    let (lines, _) = tail(&path, TAIL_MAX)?;
    link_from(session, &lines)
}

fn link_from(session: &str, lines: &[Value]) -> Option<String> {
    let host = lines.iter().rev().find_map(|v| str_at(v, "/entrypoint"))?;
    (host == "claude-vscode").then(|| format!("vscode://anthropic.claude-code/open?session={session}"))
}

fn children(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()
}

fn with_ext(dir: &Path, ext: &'static str) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(move |p| p.extension().is_some_and(|x| x == ext))
}

/// Hỏi thẳng từng file: mục trong thư mục của NTFS có thể còn ghi giờ cũ khi công cụ vẫn mở file.
fn stamp(path: &Path, tool: Tool) -> Option<Stamp> {
    let of = |p: &Path| p.metadata().ok().and_then(|m| Some((m.modified().ok()?, m.len())));
    let main = of(path)?;
    if tool != Tool::Antigravity {
        return Some(main);
    }
    // SQLite ghi vào file WAL trước, file rỗng là không còn gì chờ ghi.
    let wal = of(&path.with_extension("db-wal")).filter(|w| w.1 > 0);
    Some(wal.map_or(main, |w| (main.0.max(w.0), main.1 + w.1)))
}

fn unix(t: SystemTime) -> Unix {
    t.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as Unix
}

/// Các dòng JSON trọn vẹn ở cuối file. Dòng đầu của đoạn thường bị cắt dở nên bỏ.
fn tail(path: &Path, size: u64) -> Option<(Vec<Value>, bool)> {
    let mut f = fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let from = len.saturating_sub(size);
    f.seek(SeekFrom::Start(from)).ok()?;
    let mut bytes = Vec::new();
    f.take(size).read_to_end(&mut bytes).ok()?;
    let lines = bytes.split(|&b| b == b'\n').skip(usize::from(from > 0));
    Some((lines.filter_map(|l| serde_json::from_slice(l).ok()).collect(), from == 0))
}

fn from_tail(path: &Path, parse: impl Fn(&[Value]) -> Option<Agent>) -> Option<Agent> {
    for size in [TAIL, TAIL_MAX] {
        let (lines, whole) = tail(path, size)?;
        if let Some(a) = parse(&lines) {
            return Some(a);
        }
        if whole {
            break;
        }
    }
    None
}

fn str_at<'a>(v: &'a Value, path: &str) -> Option<&'a str> {
    v.pointer(path)?.as_str().filter(|s| !s.trim().is_empty())
}

fn folder(cwd: &str) -> String {
    cwd.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or_default().to_owned()
}

fn short(s: &str) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= STEP_CHARS {
        return s;
    }
    s.chars().take(STEP_CHARS - 1).chain(['…']).collect()
}

fn blocks(v: &Value) -> &[Value] {
    v.pointer("/message/content").and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

/// Chữ do người dùng gõ. Kết quả công cụ và tin do Claude Code tự chèn thì không tính.
fn typed(v: &Value) -> Option<&str> {
    if v["type"] != "user" || v["isMeta"] == true {
        return None;
    }
    let s = str_at(v, "/message/content")
        .or_else(|| blocks(v).iter().find(|b| b["type"] == "text").and_then(|b| str_at(b, "/text")))?;
    (!s.starts_with("<command-") && !s.starts_with("<local-command")).then_some(s)
}

// ---- Claude Code ----

fn claude_agent(path: &Path, modified: Unix) -> Option<Agent> {
    let id = path.file_stem()?.to_str()?;
    from_tail(path, |lines| claude(id, lines, modified))
}

fn claude(id: &str, lines: &[Value], modified: Unix) -> Option<Agent> {
    let own = |v: &&Value| v["isSidechain"] != true;
    let mut state = None;
    let mut step = String::new();
    let mut at = None;
    for v in lines.iter().rev().filter(own) {
        let kind = v["type"].as_str().unwrap_or_default();
        if kind == "assistant" {
            at = str_at(v, "/timestamp").and_then(parse_iso_unix);
            if v["isApiErrorMessage"] == true {
                state = Some(AgentState::Failed);
            } else if let Some(tool) = blocks(v).iter().rev().find(|b| b["type"] == "tool_use") {
                let asks = matches!(tool["name"].as_str(), Some("AskUserQuestion" | "ExitPlanMode"));
                state = Some(if asks { AgentState::WaitingInput } else { AgentState::Running });
                step = claude_step(tool);
            } else if matches!(str_at(v, "/message/stop_reason"), Some("end_turn" | "stop_sequence" | "max_tokens" | "refusal"))
            {
                state = Some(AgentState::Done);
            } else {
                state = Some(AgentState::Running);
                step = t!("Đang nghĩ", "Thinking").into();
            }
        } else if kind == "user" && v["isMeta"] != true {
            let cut = |s: &str| s.starts_with("[Request interrupted");
            let interrupted = typed(v).is_some_and(cut)
                || blocks(v).iter().any(|b| str_at(b, "/text").is_some_and(cut));
            if !interrupted && typed(v).is_none() && !blocks(v).iter().any(|b| b["type"] == "tool_result") {
                continue;
            }
            at = str_at(v, "/timestamp").and_then(parse_iso_unix);
            state = Some(if interrupted { AgentState::Done } else { AgentState::Running });
            step = t!("Đang nghĩ", "Thinking").into();
        }
        if state.is_some() {
            break;
        }
    }
    let state = state?;
    let last = |f: &dyn Fn(&Value) -> Option<String>| lines.iter().rev().filter(own).find_map(f);
    let title = last(&|v| str_at(v, "/customTitle").map(short))
        .or_else(|| last(&|v| str_at(v, "/aiTitle").map(short)))
        .or_else(|| last(&|v| str_at(v, "/lastPrompt").or_else(|| typed(v)).map(short)));
    let project = last(&|v| str_at(v, "/cwd").map(folder)).unwrap_or_default();
    let model = last(&|v| str_at(v, "/message/model").filter(|m| !m.starts_with('<')).map(str::to_owned));
    let asked = lines.iter().rev().filter(own).find(|v| typed(v).is_some());
    let since = match state {
        AgentState::Running => asked.and_then(|v| str_at(v, "/timestamp")).and_then(parse_iso_unix),
        _ => at,
    };
    if state == AgentState::Running && let Some(todo) = todos(lines) {
        step = format!("{todo} · {step}");
    }
    let (tool, name) = display("claude", &model.unwrap_or_default());
    Some(Agent {
        id: format!("claude:{id}"),
        title: title.unwrap_or_else(|| project.clone()),
        project,
        tool,
        name,
        state,
        since: since.unwrap_or(modified),
        child: false,
        step: if state == AgentState::Done { String::new() } else { step },
    })
}

/// Tiến độ danh sách việc trong lượt này, ví dụ `3/7`.
fn todos(lines: &[Value]) -> Option<String> {
    let turn = lines.iter().rev().take_while(|v| typed(v).is_none());
    let list = turn.flat_map(blocks).find(|b| b["name"] == "TodoWrite")?.pointer("/input/todos")?.as_array()?;
    let done = list.iter().filter(|t| t["status"] == "completed").count();
    (!list.is_empty()).then(|| format!("{done}/{}", list.len()))
}

fn claude_step(tool: &Value) -> String {
    let input = |key: &str| tool["input"][key].as_str().unwrap_or_default();
    let file = |key: &str| folder(input(key));
    let name = tool["name"].as_str().unwrap_or_default();
    short(&match name {
        "Bash" | "PowerShell" => {
            let what = if input("description").is_empty() { input("command") } else { input("description") };
            tf!("Chạy lệnh: {what}", "Running: {what}")
        }
        "Edit" | "MultiEdit" => tf!("Sửa {}", "Editing {}", file("file_path")),
        "NotebookEdit" => tf!("Sửa {}", "Editing {}", file("notebook_path")),
        "Write" => tf!("Viết {}", "Writing {}", file("file_path")),
        "Read" => tf!("Đọc {}", "Reading {}", file("file_path")),
        "Grep" | "Glob" => tf!("Tìm {}", "Searching {}", input("pattern")),
        "Agent" | "Task" => tf!("Agent con: {}", "Subagent: {}", input("description")),
        "WebSearch" => tf!("Tìm trên mạng: {}", "Web search: {}", input("query")),
        "WebFetch" => t!("Đọc trang web", "Reading a web page").into(),
        "AskUserQuestion" => t!("Đang hỏi bạn", "Asking you").into(),
        "ExitPlanMode" => t!("Chờ bạn duyệt kế hoạch", "Plan needs approval").into(),
        "TodoWrite" => t!("Cập nhật danh sách việc", "Updating the task list").into(),
        _ => tf!("Dùng {}", "Using {}", name.rsplit("__").next().unwrap_or(name)),
    })
}

// ---- Codex ----

fn codex_agent(path: &Path, modified: Unix) -> Option<Agent> {
    let mut first = Vec::new();
    fs::File::open(path).ok()?.take(HEAD_MAX).read_to_end(&mut first).ok()?;
    let meta: Value = serde_json::from_slice(first.split(|&b| b == b'\n').next()?).ok()?;
    // Agent con của Codex có file riêng, không phải phiên bạn đang chờ.
    let child = meta.pointer("/payload/source/subagent").is_some();
    let id = str_at(&meta, "/payload/id")?;
    let cwd = str_at(&meta, "/payload/cwd").unwrap_or_default();
    from_tail(path, |lines| codex(id, cwd, child, lines, modified))
}

fn codex(id: &str, cwd: &str, child: bool, lines: &[Value], modified: Unix) -> Option<Agent> {
    let time = |v: &Value| str_at(v, "/timestamp").and_then(parse_iso_unix);
    let kind = |v: &Value| str_at(v, "/payload/type").unwrap_or_default().to_owned();
    let (mut state, mut step, mut at) = (None, String::new(), None);
    for v in lines.iter().rev() {
        let found = match (v["type"].as_str().unwrap_or_default(), kind(v).as_str()) {
            ("event_msg", "task_complete" | "turn_aborted") => Some(AgentState::Done),
            ("event_msg", "error") => Some(AgentState::Failed),
            ("response_item", "function_call" | "custom_tool_call" | "local_shell_call" | "web_search_call") => {
                step = codex_step(&v["payload"]);
                Some(AgentState::Running)
            }
            ("event_msg", "task_started" | "user_message" | "agent_message" | "agent_reasoning")
            | ("response_item", "reasoning" | "function_call_output" | "custom_tool_call_output") => {
                step = t!("Đang nghĩ", "Thinking").into();
                Some(AgentState::Running)
            }
            _ => None,
        };
        if found.is_some() {
            (state, at) = (found, time(v));
            break;
        }
    }
    let state = state?;
    let started = lines.iter().rev().find(|v| kind(v) == "task_started").and_then(time);
    let title = lines.iter().rev().filter(|v| kind(v) == "user_message").find_map(|v| str_at(v, "/payload/message")).map(short);
    let model = lines.iter().rev().filter(|v| v["type"] == "turn_context").find_map(|v| str_at(v, "/payload/model"));
    let project = folder(cwd);
    let (tool, name) = display("codex", model.unwrap_or_default());
    Some(Agent {
        id: format!("codex:{id}"),
        title: title.unwrap_or_else(|| project.clone()),
        project,
        tool,
        name,
        state,
        since: if state == AgentState::Running { started } else { at }.unwrap_or(modified),
        child,
        step,
    })
}

fn codex_step(call: &Value) -> String {
    let name = call["name"].as_str().unwrap_or_default();
    let args: Value = call["arguments"].as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
    let command = match args.get("command").or_else(|| args.get("cmd")) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a.last().and_then(Value::as_str).unwrap_or_default().to_owned(),
        _ => String::new(),
    };
    short(&if !command.is_empty() {
        tf!("Chạy lệnh: {command}", "Running: {command}")
    } else if name == "apply_patch" {
        t!("Sửa file", "Editing files").into()
    } else if call["type"] == "web_search_call" {
        t!("Tìm trên mạng", "Searching the web").into()
    } else if name.is_empty() {
        t!("Chạy lệnh", "Running a command").into()
    } else {
        tf!("Dùng {name}", "Using {name}")
    })
}

// ---- Antigravity ----

fn open(path: &Path) -> Option<Connection> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    db.busy_timeout(Duration::from_millis(50)).ok()?;
    Some(db)
}

fn antigravity_agent(root: &Path, path: &Path, modified: Unix, quiet: i64) -> Option<Agent> {
    let id = path.file_stem()?.to_str()?;
    let db = open(path)?;
    let mut stmt = db.prepare("SELECT idx,step_type,status FROM steps ORDER BY idx DESC LIMIT 8").ok()?;
    let steps: Vec<(i64, i64, i64)> =
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).ok()?.collect::<Result<_, _>>().ok()?;
    let info = open(&root.join("conversation_summaries.db")).and_then(|db| {
        db.query_row(
            "SELECT title,workspace_uris,status,parent_conversation_id<>'' FROM conversation_summaries WHERE conversation_id=?1",
            [id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, bool>(3)?)),
        )
        .ok()
    });
    let (title, uris, status, child) = info.unwrap_or_default();
    let busy = status.ends_with("_RUNNING") || status.ends_with("_BUSY");
    let (state, step) = antigravity_state(&steps, busy, quiet)?;
    let project = serde_json::from_str::<Vec<String>>(&uris).ok().and_then(|u| u.first().map(|s| folder(s))).unwrap_or_default();
    Some(Agent {
        id: format!("antigravity:{id}"),
        title: if title.is_empty() { "Antigravity".into() } else { short(&title) },
        project,
        tool: Tool::Antigravity,
        name: "Antigravity".into(),
        state,
        since: modified,
        child,
        step,
    })
}

/// Số trong cột `status`: 1 chờ tới lượt, 2 đang chạy, 8 đang viết, 9 chờ người dùng, 11 xếp hàng. Còn lại là đã dừng.
fn antigravity_state(steps: &[(i64, i64, i64)], busy: bool, quiet: i64) -> Option<(AgentState, String)> {
    let &(last, kind, _) = steps.first()?;
    let label = |kind: i64| {
        let what = match kind {
            5 | 24 | 86 => t!("Sửa file", "Editing files"),
            7 | 25 | 73 | 84 => t!("Tìm trong code", "Searching code"),
            8 | 13 | 32 | 47 => t!("Đọc file", "Reading files"),
            9 => t!("Xem thư mục", "Listing folders"),
            21 | 28 | 65 | 100 | 112 => t!("Chạy lệnh", "Running a command"),
            31 | 33 => t!("Tìm trên mạng", "Searching the web"),
            56 | 60..=67 => t!("Dùng trình duyệt", "Using the browser"),
            127 => t!("Chạy agent con", "Running a subagent"),
            14 | 15 => t!("Đang nghĩ", "Thinking"),
            _ => t!("Dùng công cụ", "Using a tool"),
        };
        tf!("Bước {} · {what}", "Step {} · {what}", last + 1)
    };
    if let Some(&(_, kind, _)) = steps.iter().find(|s| s.2 == 9) {
        // 138 là câu hỏi, 82 là báo cho người dùng.
        let state = if matches!(kind, 138 | 82) { AgentState::WaitingInput } else { AgentState::WaitingCommand };
        return Some((state, label(kind)));
    }
    if let Some(&(_, kind, _)) = steps.iter().find(|s| matches!(s.2, 1 | 2 | 8 | 11)) {
        return Some((AgentState::Running, label(kind)));
    }
    // 17 là tin báo lỗi. Giữa hai bước mọi thứ đều "xong", nên chờ file im một lúc mới tin.
    if kind == 17 {
        return Some((AgentState::Failed, String::new()));
    }
    let gap = if kind == 15 { 8 } else { 60 };
    if busy || quiet <= gap {
        return Some((AgentState::Running, label(kind)));
    }
    Some((AgentState::Done, String::new()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tool(name: &str, input: Value) -> Value {
        json!({"type":"assistant","timestamp":"2026-12-29T06:01:00.000Z","cwd":"d:\\Work\\Door_M5",
            "message":{"model":"claude-opus-5-6","stop_reason":"tool_use","content":[{"type":"tool_use","name":name,"input":input}]}})
    }
    fn ask(s: &str) -> Value {
        json!({"type":"user","timestamp":"2026-12-29T06:00:00.000Z","message":{"content":s}})
    }

    #[test]
    fn claude_shows_the_step_then_done_or_stopped() {
        let mut l = vec![ask("sửa giúp"), json!({"type":"ai-title","aiTitle":"Sửa thanh"}), tool("Edit", json!({"file_path":"D:\\a\\bar.rs"}))];
        l.push(json!({"type":"queue-operation"}));
        let a = claude("x", &l, 0).unwrap();
        assert_eq!((a.state, a.step.as_str(), a.title.as_str(), a.project.as_str()), (AgentState::Running, "Sửa bar.rs", "Sửa thanh", "Door_M5"));
        assert_eq!((a.id.as_str(), a.name.as_str(), a.since), ("claude:x", "Opus", parse_iso_unix("2026-12-29T06:00:00Z").unwrap()));

        l.push(tool("TodoWrite", json!({"todos":[{"status":"completed"},{"status":"in_progress"}]})));
        l.push(tool("Bash", json!({"command":"cargo test","description":"Chạy test"})));
        assert_eq!(claude("x", &l, 0).unwrap().step, "1/2 · Chạy lệnh: Chạy test");
        // Agent con ghi chung file không được đổi trạng thái của phiên chính.
        l.push(json!({"type":"assistant","isSidechain":true,"message":{"stop_reason":"end_turn","content":[]}}));
        assert_eq!(claude("x", &l, 0).unwrap().state, AgentState::Running);
        l.push(tool("AskUserQuestion", json!({})));
        assert_eq!(claude("x", &l, 0).unwrap().state, AgentState::WaitingInput);

        let mut stopped = l.clone();
        stopped.push(json!({"type":"user","message":{"content":[{"type":"text","text":"[Request interrupted by user]"}]}}));
        assert_eq!(claude("x", &stopped, 0).unwrap().state, AgentState::Done);
        l.push(json!({"type":"assistant","timestamp":"2026-12-29T06:05:00Z","message":{"stop_reason":"end_turn","content":[{"type":"text","text":"xong"}]}}));
        l.push(ask("<command-name>/clear</command-name>"));
        let a = claude("x", &l, 0).unwrap();
        assert_eq!((a.state, a.step.as_str(), a.since), (AgentState::Done, "", parse_iso_unix("2026-12-29T06:05:00Z").unwrap()));
        assert!(claude("x", &[json!({"type":"summary"})], 0).is_none());
    }

    #[test]
    fn only_vscode_sessions_get_a_link() {
        let from = |host: &str| link_from("s", &[json!({"entrypoint": host}), json!({"type":"ai-title"})]);
        assert_eq!(from("claude-vscode").as_deref(), Some("vscode://anthropic.claude-code/open?session=s"));
        assert_eq!(from("cli"), None);
        assert_eq!(link("claude:x&prompt=y"), None);
        assert_eq!(link("codex:00000000-0000-0000-0000-000000000000"), None);
    }

    #[test]
    fn codex_shows_the_command_then_done() {
        let ev = |kind: &str| json!({"timestamp":"2026-12-29T06:00:00Z","type":"event_msg","payload":{"type":kind,"message":"build đi"}});
        let mut l = vec![json!({"type":"turn_context","payload":{"model":"gpt-6"}}), ev("task_started"), ev("user_message"),
            json!({"type":"response_item","payload":{"type":"function_call","name":"shell","arguments":"{\"command\":[\"bash\",\"-lc\",\"make\"]}"}})];
        l.push(ev("token_count"));
        let a = codex("y", "d:\\Work\\LAB", false, &l, 0).unwrap();
        assert_eq!((a.state, a.step.as_str(), a.title.as_str(), a.project.as_str()), (AgentState::Running, "Chạy lệnh: make", "build đi", "LAB"));
        l.push(ev("task_complete"));
        assert_eq!(codex("y", "", false, &l, 0).unwrap().state, AgentState::Done);
    }

    #[test]
    fn antigravity_reads_step_status() {
        let state = |s: &[(i64, i64, i64)], busy, quiet| antigravity_state(s, busy, quiet).unwrap();
        assert_eq!(state(&[(9, 21, 2), (8, 15, 3)], false, 0), (AgentState::Running, "Bước 10 · Chạy lệnh".into()));
        assert_eq!(state(&[(9, 21, 9)], true, 0).0, AgentState::WaitingCommand);
        assert_eq!(state(&[(9, 138, 9)], true, 0).0, AgentState::WaitingInput);
        assert_eq!(state(&[(9, 17, 3)], false, 0).0, AgentState::Failed);
        assert_eq!(state(&[(9, 132, 3)], false, 30).0, AgentState::Running);
        assert_eq!(state(&[(9, 15, 3)], false, 30).0, AgentState::Done);
        assert_eq!(state(&[(9, 15, 3)], true, 30).0, AgentState::Running);
        assert!(antigravity_state(&[], false, 0).is_none());
    }

    #[test]
    fn long_tool_result_makes_it_read_further_back() {
        let path = env::temp_dir().join(format!("pilune-local-{}.jsonl", std::process::id()));
        let big = json!({"type":"attachment","text":"x".repeat(TAIL as usize + 10)});
        fs::write(&path, format!("{}\n{}\n{big}\n{{\"dở", ask("a"), tool("Read", json!({"file_path":"/a/b.rs"})))).unwrap();
        assert_eq!(claude_agent(&path, 0).unwrap().step, "Đọc b.rs");
        fs::remove_file(path).unwrap();
    }

    /// Chạy tay trên máy thật: `cargo test -p pilune-platform local_agents -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_sessions() {
        let mut local = Local::new().unwrap();
        let now = unix(SystemTime::now());
        let at = std::time::Instant::now();
        let list = local.read(now);
        println!("lần đầu {:?}", at.elapsed());
        let at = std::time::Instant::now();
        local.read(now);
        println!("lần sau {:?}", at.elapsed());
        for a in list {
            println!("{:?} {:?} {} | {} | {} | {} | {}s", a.tool, a.state, a.name, a.title, a.project, a.step, now - a.since);
        }
    }
}
