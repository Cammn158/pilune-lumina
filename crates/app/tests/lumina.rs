//! Viên thuốc Lumina và pill báo tin khi thanh đang ẩn, đặt trên nền giả thanh tab trình duyệt.
//!
//! `PILUNE_LUMINA=<thư mục>` thì ghi mọi trạng thái ra một PNG để soi bằng mắt.
use pilune::{frames, view::Cx};
use pilune_core::app::{App, Pill};
use pilune_core::color::{Color, WHITE};
use pilune_core::config::AutoHide;
use pilune_core::data::{Agent, AgentState, Bitmap, Pic, Tool};
use pilune_core::msg::{Action, Event, Msg};
use pilune_core::{lang, sample};
use pilune_ui::node::{Align, Kind, Node, col, row, stack, text};
use pilune_ui::{Frame, Ink, layout, paint, save_png};
use std::sync::Arc;

const W: f32 = 900.;
const LONG: &str = "Chạy lệnh: Build the interface tests, then run the suites side by side";

fn agent(id: &str, tool: Tool, name: &str, state: AgentState, step: &str, ago: i64, app: &App) -> Agent {
    Agent {
        id: id.into(), title: "Nâng cấp panel theo Pi kết hợp Taiji".into(), project: "pilune-khang".into(),
        tool, name: name.into(), state, step: step.into(), since: app.unix() - ago, ..app.agents.as_ref().unwrap()[0].clone()
    }
}

fn sample_app() -> App {
    sample::app(&|_| Pic(Arc::new(Bitmap { w: 1, h: 1, px: vec![255; 4] })))
}

fn base(under: bool) -> App {
    let mut app = sample_app();
    app.media = None;
    app.config.bar.auto_hide = AutoHide::Always;
    app.config.bar.lumina_reveal = true;
    app.config.bar.gap = 10;
    app.config.bar.height = 34;
    app.bar_up = None;
    app.pill = Pill::Date;
    app.taskbar_shown = false;
    if under {
        let screen = app.monitors[0].rect;
        app.on(app.now, Msg::Event(Event::BarWindows(vec![(0, true, screen)])));
        app.on(app.now + 1_000, Msg::Event(Event::Wake));
    }
    app
}

/// Cho phát một bài đã có lời, đang ở câu thứ hai. `words` rỗng là không tìm thấy lời.
fn play(app: &mut App, title: &str, words: &str) {
    use pilune_core::{data::Media, lyrics};
    let m = Media { title: title.into(), artist: "RPT MCK".into(), playing: true, position: 5_000, at: app.now, length: 196_000, ..sample_app().media.unwrap() };
    let key = lyrics::track_key(&m).unwrap();
    app.on(app.now, Msg::Event(Event::Media(Some(m))));
    let found = (!words.is_empty()).then(|| lyrics::parse_lrc(&format!("[00:01.00]Ừ\n[00:04.00]{words}\n[00:09.00]Câu kế tiếp của bài hát này")));
    app.on(app.now, Msg::Event(Event::Lyrics(key, found)));
}

fn at(x: f32, y: f32, n: Node<Action>) -> Node<Action> {
    col([row([]).size(1., y), row([row([]).size(x, 1.), n])])
}

fn strip(ink: &Ink, name: &str, app: &App) -> Node<Action> {
    let cx = Cx::new(app, 0, ink);
    let mut all: Vec<Frame<Action>> = frames::pill(&cx, W);
    all.extend(frames::tucked_frames(&cx, W).into_iter().skip(1));
    let tabs = row((0..5).map(|i| {
        row([text(["Taiji - ChatGPT", "Pilune - GitHub", "ESP-IDF docs", "Google Lịch", "YouTube"][i], 12., 400).color(WHITE.alpha(0.85))])
            .size(170., 34.).pad(12., 0., 8., 0.).align(Align::Center).bg(Color::rgb(0x3c3f45)).radius(9.)
    }).collect::<Vec<_>>()).gap(6.).pad(6., 6., 0., 0.);
    let mut kids = vec![tabs];
    for f in all {
        let mut n = f.content.size(f.rect.w, f.rect.h);
        if n.fill.is_none() { n.fill = Some(f.fill); }
        if n.radius == 0. { n.radius = f.radius[2]; }
        kids.push(at(f.rect.x, f.rect.y, n));
    }
    let scene = stack(kids).size(W, 56.).justify(Align::Start).align(Align::Start).bg(Color::rgb(0x202226));
    col([text(name.to_owned(), 11., 500).color(WHITE.alpha(0.6)), scene]).gap(3.)
}

#[test]
fn every_tucked_state_fits_its_frame() {
    lang::set_english(false);
    let ink = Ink::new().unwrap();
    let run = |a: &App, step: &str, ago| agent("claude:a", Tool::Claude, "Opus", AgentState::Running, step, ago, a);
    let state = |a: &App, s| agent("claude:a", Tool::Claude, "Opus", s, "", 180, a);
    let more = |a: &App| [
        agent("codex:b", Tool::Codex, "GPT-5", AgentState::Running, "Sửa main.cc", 5000, a),
        agent("antigravity:c", Tool::Antigravity, "Neon", AgentState::Running, "Bước 12", 5000, a),
    ];
    let mut out = Vec::new();
    for under in [false, true] {
        let tag = if under { "có cửa sổ bên dưới" } else { "màn hình trống" };
        let mut push = |name: &str, list: &dyn Fn(&App) -> Vec<Agent>| {
            let mut app = base(under);
            let list = list(&app);
            // Đi đúng đường thật: chạy trước, rồi xong.
            let before: Vec<_> = list.iter().cloned().map(|a| Agent { state: AgentState::Running, since: a.since - 750, ..a }).collect();
            app.on(app.now + 10, Msg::Event(Event::Agents(Some(before))));
            app.on(app.now + 20, Msg::Event(Event::Agents(Some(list))));
            if app.pill.is_news() {
                out.push(strip(&ink, &format!("{tag} · TIN · {name}"), &app));
                app.on(app.now + 60_000, Msg::Event(Event::Wake));
            }
            out.push(strip(&ink, &format!("{tag} · {name}"), &app));
        };
        push("không có AI", &|_| vec![]);
        push("đang chạy", &|a| vec![run(a, "Sửa bar.rs", 190)]);
        push("chạy, chữ dài, +2", &|a| { let mut v = vec![run(a, LONG, 4000)]; v.extend(more(a)); v });
        push("hỏi bạn", &|a| vec![state(a, AgentState::WaitingInput)]);
        push("đã xong", &|a| vec![state(a, AgentState::Done)]);
        push("bị lỗi, +2", &|a| { let mut v = vec![agent("claude:a", Tool::Claude, "Opus", AgentState::Failed, "", 5, a)]; v.extend(more(a)); v });
    }
    // Lỡ hai thông báo: chuông trên cả bản đủ chữ lẫn bản nhỏ. Còn taskbar thì không lặp lại đồng hồ.
    for (under, taskbar) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut app = base(under);
        let list = vec![run(&app, "Sửa bar.rs", 190)];
        app.agents = None;
        app.taskbar_shown = taskbar;
        for (id, n) in app.notices.clone().into_iter().take(2).enumerate() {
            let n = pilune_core::data::Notice { id: 900 + id as u32, at: app.unix() + 5, title: format!("Tin {id}"), body: format!("Nội dung {id}"), ..n };
            app.on(app.now + 10, Msg::Event(Event::Notice(n)));
        }
        app.on(app.now + 90_000, Msg::Event(Event::Wake));
        app.on(app.now + 90_000, Msg::Event(Event::Wake));
        assert_eq!(app.unseen_notices(0), 2);
        out.push(strip(&ink, &format!("hai tin chưa xem, {}", if taskbar { "còn taskbar" } else { "đã tắt taskbar" }), &app));
        app.on(app.now + 10, Msg::Event(Event::Agents(Some(list))));
        out.push(strip(&ink, "như trên, có AI đang chạy", &app));
    }
    // Nhạc: có lời, chưa có lời, tên rất dài, có AI chạy cùng, AI vừa xong thì nhường chỗ.
    for under in [false, true] {
        let tag = if under { "có cửa sổ bên dưới" } else { "màn hình trống" };
        for (name, title, words, ai) in [
            ("nhạc có lời", "IDK", "Đôi khi anh không biết phải nói gì với em", 0),
            ("câu rất dài, có 3 AI chạy", "IDK", LONG, 3),
            ("nhạc chưa có lời", "IDK", "", 0),
            ("video tên dài, có AI chạy", LONG, "", 1),
        ] {
            let mut app = base(under);
            let mut list = vec![run(&app, "Sửa bar.rs", 190)];
            list.extend(more(&app));
            list.truncate(ai);
            app.agents = None;
            play(&mut app, title, words);
            app.on(app.now + 5, Msg::Event(Event::Agents(Some(list))));
            assert!(app.capsule_song().is_some());
            out.push(strip(&ink, &format!("{tag} · {name}"), &app));
        }
    }
    let mut app = base(false);
    app.pill = Pill::Said("Đã cắm COM17 · CH343".into());
    out.push(strip(&ink, "cắm mạch", &app));
    let sheet = col(out).gap(9.).pad(14., 12., 14., 12.).bg(Color::rgb(0x111214));
    let laid = layout(&ink, &sheet, W + 28., f32::INFINITY);
    if let Some(dir) = std::env::var_os("PILUNE_LUMINA") {
        save_png(&paint(&ink, &sheet, &laid, 1.6), &std::path::Path::new(&dir).join("lumina.png")).unwrap();
    }
    fn inside(n: &Node<Action>, l: &pilune_ui::Laid) {
        if let Kind::Row(k) | Kind::Col(k) | Kind::Stack(k) = &n.kind {
            for (n, k) in k.iter().zip(&l.kids) {
                assert!(k.rect.x + k.rect.w <= l.rect.x + l.rect.w + 1., "tràn: {:?} trong {:?}", k.rect, l.rect);
                inside(n, k);
            }
        }
    }
    inside(&sheet, &laid);
}

/// Cửa sổ chiếm nửa trái có nút ✕ nằm ngay giữa mép trên: không khung nào của Pilune được đè lên đó.
#[test]
fn nothing_covers_the_close_button_in_the_middle() {
    lang::set_english(false);
    let ink = Ink::new().unwrap();
    let mut app = base(false);
    let m = app.monitors[0].clone();
    let width = m.rect.w as f32 / m.scale;
    let half = pilune_core::data::Rect { w: m.rect.w / 2, ..m.rect };
    app.on(app.now, Msg::Event(Event::BarWindows(vec![(0, false, half)])));
    app.on(app.now + 1_000, Msg::Event(Event::Wake));
    let buttons = (width * 0.5 - 138., width * 0.5);
    let boxes = |app: &App| {
        let cx = Cx::new(app, 0, &ink);
        let mut all = frames::tucked_frames(&cx, width);
        all.extend(frames::pill(&cx, width));
        for f in &all {
            assert!(f.rect.x >= buttons.1 || f.rect.x + f.rect.w <= buttons.0, "{:?} đè lên {buttons:?}", f.rect);
            assert!(f.rect.x >= 0. && f.rect.x + f.rect.w <= width);
        }
        all.pop().unwrap().rect
    };
    let list = |app: &App, s| Msg::Event(Event::Agents(Some(vec![agent("claude:a", Tool::Claude, "Opus", s, LONG, 60, app)])));
    let run = list(&app, AgentState::Running);
    app.on(app.now + 10, run);
    let small = boxes(&app);
    app.on(app.now + 20, Msg::Do(0, Action::LuminaWake(true)));
    let open = boxes(&app);
    assert!(small.w < 150. && open.w > 300.);
    assert!(open.x <= small.x && open.x + open.w >= small.x + small.w, "mở rộng thì vẫn nằm dưới chuột");
    app.on(app.now + 30, Msg::Do(0, Action::BarSwipe(60)));
    boxes(&app);
    app.on(app.now + 40, Msg::Do(0, Action::BarSwipe(0)));
    app.on(app.now + 50, Msg::Do(0, Action::LuminaWake(false)));
    // Có nhạc cũng vậy, cả bản nhỏ lẫn bản đủ chữ.
    play(&mut app, "IDK", LONG);
    let small = boxes(&app);
    app.on(app.now + 10, Msg::Do(0, Action::LuminaWake(true)));
    let open = boxes(&app);
    assert!(open.w > small.w && open.x <= small.x && open.x + open.w >= small.x + small.w);
    app.on(app.now + 10, Msg::Do(0, Action::LuminaWake(false)));
    let done = list(&app, AgentState::Done);
    app.on(app.now + 60, done);
    assert!(app.pill.is_news());
    boxes(&app);
}

/// Đang hát thì đổi câu không làm viên thuốc đổi bề rộng, và nó không rộng quá chỗ chừa cho nó.
#[test]
fn singing_keeps_the_capsule_steady() {
    lang::set_english(false);
    let ink = Ink::new().unwrap();
    for under in [false, true] {
        let mut app = base(under);
        let [ask, back] = [AgentState::WaitingInput, AgentState::Running].map(|s| vec![agent("claude:a", Tool::Claude, "Opus", s, "", 5, &app)]);
        app.agents = None;
        play(&mut app, "IDK", LONG);
        let capsule = |app: &App| frames::tucked_frames(&Cx::new(app, 0, &ink), 1920.).pop().unwrap();
        let first = capsule(&app);
        assert_eq!(app.current_lyric(), Some(LONG));
        app.on(app.now + 5_000, Msg::Event(Event::Wake));
        assert_eq!(app.current_lyric(), Some("Câu kế tiếp của bài hát này"));
        let next = capsule(&app);
        assert!(first != next && first.rect == next.rect, "{:?} rồi {:?}", first.rect, next.rect);
        assert!(first.rect.w <= if under { 280. } else { 370. }, "{:?}", first.rect);
        // AI cần bạn thì viên thuốc nói về AI trước, trả lời xong thì quay lại bài hát.
        app.on(app.now + 10, Msg::Event(Event::Agents(Some(ask))));
        assert!(app.capsule_song().is_none());
        app.on(app.now + 20, Msg::Event(Event::Agents(Some(back))));
        assert!(app.capsule_song().is_some());
    }
}

/// Trang Agent và trang Cổng dev với dữ liệu giống máy thật.
#[test]
fn agent_and_board_pages() {
    use pilune_core::{app::Open, data::Board, msg::{Page, Place}};
    lang::set_english(false);
    let ink = Ink::new().unwrap();
    let mut app = base(false);
    let first = vec![
        agent("claude:a", Tool::Claude, "Opus", AgentState::WaitingInput, "", 40, &app),
        agent("claude:b", Tool::Claude, "Opus", AgentState::Running, LONG, 4000, &app),
        agent("antigravity:c", Tool::Antigravity, "Neon", AgentState::Running, "Bước 12 · Chạy lệnh", 200, &app),
        agent("claude:d", Tool::Claude, "Opus", AgentState::Running, "", 1200, &app),
        Agent { title: "Nạp esp32s3 · COM17".into(), project: String::new(), ..agent("build:1:1", Tool::Other, "PlatformIO", AgentState::Running, "Đang nạp", 20, &app) },
    ];
    let mut then = first.clone();
    (then[3].state, then[3].since) = (AgentState::Done, app.unix() - 100);
    then.push(agent("codex:e", Tool::Codex, "GPT-5", AgentState::Failed, "", 600, &app));
    app.on(app.now + 10, Msg::Event(Event::Agents(Some(first))));
    app.on(app.now + 20, Msg::Event(Event::Agents(Some(then))));
    app.on(app.now + 30, Msg::Event(Event::Boards(vec![
        Board { com: "COM17".into(), name: "CH343".into(), user: "esptool".into() },
        Board { com: "COM5".into(), name: "ESP32-S3 USB JTAG/serial debug unit".into(), user: String::new() },
    ])));
    let mut out = Vec::new();
    for page in [Page::Home, Page::Agents, Page::Ports] {
        app.open = Some(Open { monitor: 0, place: Place::Panel(page), held: true });
        let f = frames::pill(&Cx::new(&app, 0, &ink), W).remove(0);
        assert!(f.rect.w > 200. && f.rect.h > 100.);
        out.push(f.content.size(f.rect.w, f.rect.h).bg(Color::rgb(0x17120f)));
    }
    if let Some(dir) = std::env::var_os("PILUNE_LUMINA") {
        let sheet = row(out).gap(14.).pad(14., 14., 14., 14.).align(Align::Start).bg(Color::rgb(0x33363c));
        let laid = layout(&ink, &sheet, f32::INFINITY, f32::INFINITY);
        save_png(&paint(&ink, &sheet, &laid, 1.4), &std::path::Path::new(&dir).join("trang.png")).unwrap();
    }
}

#[test]
fn apart_pill_does_not_duplicate_song_or_agent_on_tucked_bar() {
    use pilune_core::config::{Edge, PillEdge};
    use pilune_ui::node::{Kind, Node};

    fn texts(n: &Node<Action>, out: &mut Vec<String>) {
        if let Kind::Text(s, _) = &n.kind {
            out.push(s.clone());
        }
        if let Kind::Row(k) | Kind::Col(k) | Kind::Stack(k) = &n.kind {
            for c in k {
                texts(c, out);
            }
        }
    }

    lang::set_english(false);
    let ink = Ink::new().unwrap();
    let mut app = base(false);
    app.config.bar.position = Edge::Top;
    app.config.pill.edge = PillEdge::Bottom;
    play(&mut app, "IDK", LONG);
    let capsule = frames::tucked_frames(&Cx::new(&app, 0, &ink), 1920.).pop().unwrap();
    let mut out = Vec::new();
    texts(&capsule.content, &mut out);
    assert!(out.iter().all(|s| !s.contains("IDK") && !s.contains(LONG) && !s.contains("Opus")), "{out:?}");
}
