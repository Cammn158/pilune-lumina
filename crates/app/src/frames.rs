//! Đặt thanh, pill, bảng, thẻ và menu vào màn hình. Hàm thuần: cùng trạng thái thì ra cùng danh sách khung.

use pilune_core::{t, tf};
use pilune_core::color::{BAD, BLACK, Color, MUTED, OK, WHITE, adjust_chroma};
use pilune_core::data::{Agent, AgentState, Media};
use pilune_core::config::Config;
use pilune_core::msg::{Action, Card, Menu, Page, Place};
use pilune_core::settings;
use pilune_ui::node::{
    Align, Fill, Gesture, Key, Kind, Len, Motion, Node, Shape as UiShape, col, icon, pic, row, shape, stack, text,
};
use pilune_ui::{Frame, Laid, RectF, Shadow, layout};

use crate::view::{self, Cluster, Cx};

const CLEAR: Fill = Fill::Color(BLACK.alpha(0.0));
const EDGE: f32 = 14.0;

/// Chiều cao của dải mà thanh hoặc pill nằm trong đó, âm khi ở mép dưới. Dáng Notch dính liền mép nên cửa sổ phóng to nằm sát nó.
fn strip(c: &Config, below: bool) -> f32 {
    let h = c.bar_height_reserved();
    if below { -h } else { h }
}

/// Dải của thanh, dù nó có giữ chỗ hay không.
pub fn bar_strip(c: &Config) -> f32 {
    let h = c.bar_height_reserved();
    if c.bar_below() { -h } else { h }
}

/// Chỗ cần giữ trên mỗi màn hình. Thanh hay pill tự ẩn thì không giữ chỗ nào.
pub fn reserved(c: &Config) -> Vec<f32> {
    let pill = c.pill_apart() && c.pill.reserve_space;
    let bar = (!c.bar.auto_hide.enabled()).then(|| bar_strip(c));
    bar.into_iter().chain(pill.then(|| strip(c, c.pill_below()))).collect()
}

fn bar_shadow(cx: &Cx) -> Shadow {
    match cx.app.bar_style(false) {
        0 => Shadow::None,
        18 => Shadow::Small,
        percent => Shadow::Bar(percent),
    }
}

/// Mọi chỗ đứng được tính như khi thanh ở trên, thanh ở dưới thì lật lại qua giữa màn hình.
fn at_edge(cx: &Cx, r: RectF) -> RectF {
    if cx.below() { RectF { y: cx.screen_h() - r.y - r.h, ..r } } else { r }
}

/// Góc bo của khung dính mép màn hình: chỉ bo hai góc phía trong.
fn against_edge(cx: &Cx, r: f32) -> [f32; 4] {
    if cx.below() { [r, r, 0.0, 0.0] } else { [0.0, 0.0, r, r] }
}

fn frame(id: Key, rect: RectF, content: Node<Action>) -> Frame<Action> {
    Frame {
        id,
        rect,
        radius: [0.0; 4],
        fill: CLEAR,
        shadow: Shadow::None,
        opacity: 1.0,
        from: None,
        into: None,
        content,
        enter: None,
        leave: None,
    }
}

/// Khi bật kính mờ, đổi nền đặc thành `Fill::Glass` phủ màu tối của theme theo ba thanh kéo kính mờ
/// (mặc định 0,62–0,68 để chữ trắng luôn đạt tương phản >= 4,5 kể cả trên nền trắng hoàn toàn phía sau).
pub fn glass_fill(cx: &Cx, fill: Fill) -> Fill {
    // Tránh yêu cầu DWM lấy mẫu nền game khi vừa chuyển từ independent flip sang ghép hình.
    if !cx.glass() || is_clear(&fill) || cx.app.fullscreen.get(cx.monitor) == Some(&true) {
        return fill;
    }
    let t = cx.theme();
    let tune = t.surface.glass;
    let base_a = tune.wash_alpha();
    let chroma = tune.chroma_scale();
    let tone = |c: Color| {
        if (chroma - 1.0).abs() < 0.01 { c } else { adjust_chroma(c, chroma) }
    };
    let top_c = tone(t.top);
    let deep_c = tone(t.deep);
    let tint = match fill {
        Fill::Down(_) => Fill::Down(vec![
            (0.0, top_c.alpha((base_a + 0.06).min(0.95))),
            (210.0, deep_c.alpha(base_a)),
        ]),
        Fill::Fade(_) => Fill::Fade(vec![
            (0.0, top_c.alpha((base_a + 0.04).min(0.95))),
            (1.0, deep_c.alpha(base_a)),
        ]),
        Fill::Color(_) | Fill::Pic(_) => Fill::Color(deep_c.alpha(base_a)),
        Fill::Glass(_) => return fill,
    };
    Fill::Glass(Box::new(tint))
}

fn scale_fill_alpha(fill: Fill, scale: f32) -> Fill {
    match fill {
        Fill::Color(c) => Fill::Color(c.alpha(c.a * scale)),
        Fill::Fade(stops) => Fill::Fade(stops.into_iter().map(|(t, c)| (t, c.alpha(c.a * scale))).collect()),
        Fill::Down(stops) => Fill::Down(stops.into_iter().map(|(t, c)| (t, c.alpha(c.a * scale))).collect()),
        Fill::Glass(inner) => {
            if scale <= 0.01 {
                CLEAR
            } else {
                Fill::Glass(Box::new(scale_fill_alpha(*inner, scale)))
            }
        }
        Fill::Pic(p) => Fill::Pic(p),
    }
}

fn pill_fill(cx: &Cx, fill: Fill) -> Fill {
    let base = glass_fill(cx, fill);
    let pct = cx.app.config.pill.opacity.min(100);
    if pct >= 100 {
        return base;
    }
    scale_fill_alpha(base, f32::from(pct) / 100.0)
}

/// Nhân hệ số bo góc khung; hình tròn và viên thuốc (`r >= min(w, h) / 2`) luôn giữ tròn.
pub fn scale_frame_radius(r: RectF, rad: [f32; 4], factor: f32) -> [f32; 4] {
    if (factor - 1.0).abs() < 0.001 {
        return rad;
    }
    let half = (r.w * 0.5).min(r.h * 0.5);
    rad.map(|v| if v > 0.0 && v < half - 0.5 { (v * factor).min(half) } else { v })
}

fn scale_node_radii(n: &mut Node<Action>, l: &Laid, factor: f32) {
    let half = (l.rect.w * 0.5).min(l.rect.h * 0.5);
    if n.radius > 0.0 && n.radius < half - 0.5 {
        n.radius = (n.radius * factor).min(half);
    }
    if let Kind::Row(kids) | Kind::Col(kids) | Kind::Stack(kids) = &mut n.kind {
        for (c, cl) in kids.iter_mut().zip(&l.kids) {
            scale_node_radii(c, cl, factor);
        }
    }
}

/// Áp hệ số bo góc chung và viền mảnh 1 px tại một điểm duy nhất khi dựng khung.
fn decorate(cx: &Cx, mut f: Frame<Action>, allow_border: bool) -> Frame<Action> {
    let s = cx.theme().surface;
    let factor = s.corners.factor();
    if (factor - 1.0).abs() >= 0.001 {
        f.radius = scale_frame_radius(f.rect, f.radius, factor);
        let laid = layout(cx.ink, &f.content, f.rect.w, f.rect.h);
        scale_node_radii(&mut f.content, &laid, factor);
    }
    if allow_border && s.thin_border && !is_clear(&f.fill) {
        let edge_r = f.radius[0].max(f.radius[2]);
        let border = shape(
            UiShape::Edge { width: 1.0, value: 1.0, color: WHITE.alpha(0.14) },
            Len::Px(f.rect.w),
            Len::Px(f.rect.h),
        )
        .radius(edge_r);
        f.content = stack([f.content, border]).size(f.rect.w, f.rect.h);
    }
    f
}

/// Tâm toả lò xo Lumina: mọi cụm và pill bung ra từ viên thuốc nổi ở giữa mép màn hình,
/// và khi thu gọn thì hội tụ mượt trở lại viên thuốc đó.
fn bloom_origin(cx: &Cx, screen_w: f32, r: RectF) -> RectF {
    let center_x = screen_w * 0.5;
    let mid_x = r.x + r.w * 0.5;
    let pulled_mid = mid_x + (center_x - mid_x) * 0.42;
    let w = (r.w * 0.72).clamp(28.0, r.w.max(28.0));
    let h = (r.h * 0.68).clamp(14.0, r.h.max(14.0));
    let x = pulled_mid - w * 0.5;
    let y = if cx.below() { cx.screen_h() + 2.0 } else { -h - 2.0 };
    RectF { x, y, w, h }
}

/// Điểm trượt ra từ mép màn hình khi thanh tự ẩn, hoặc khi nó hiện đè lên app toàn màn hình (`cham_mep`).
fn off_edge(cx: &Cx, r: RectF) -> Option<RectF> {
    let peeking = cx.app.fullscreen.get(cx.monitor).copied().unwrap_or(false);
    (peeking || cx.app.config.bar.auto_hide.enabled()).then(|| beyond(cx, r))
}

fn slide_edge(cx: &Cx, screen_w: f32, r: RectF) -> Option<RectF> {
    if cx.app.config.bar.lumina_reveal {
        return Some(bloom_origin(cx, screen_w, r));
    }
    off_edge(cx, r)
}

/// Dải nhận chuột của thanh tự ẩn. Thanh đang ẩn thì chỉ là một vạch trong suốt sát mép; đang hiện thì phủ hết
/// chiều cao của thanh, để chuột đi qua khoảng trống giữa các cụm vẫn tính là còn ở trên thanh.
fn edge_strip(cx: &Cx, screen_w: f32, tucked: bool) -> Frame<Action> {
    let h = if tucked { 2.0 } else { bar_strip(&cx.app.config).abs() + 6.0 };
    let area = row([]).size(screen_w, h);
    let area = if tucked { area.button(t!("Hiện thanh", "Show bar"), Action::BarShow) } else { blank_area(cx, area) };
    // The tucked line stays above apps, like the one Windows keeps for its own hidden taskbar.
    let id = if tucked { "bar-reveal" } else { BAR_SPACE[2] };
    frame(Key::of(id), at_edge(cx, RectF { x: 0.0, y: 0.0, w: screen_w, h }), area)
}

/// The frames that hold the empty parts of the bar: floating, notch and auto-hiding.
pub const BAR_SPACE: [&str; 3] = ["bar-space", "notch-band", "bar-edge"];

/// Empty gestures belong below app windows. The painted notch band stays on top.
pub fn desktop_spaces() -> [Key; 3] {
    [BAR_SPACE[0], BAR_SPACE[2], "desktop-corner"].map(Key::of)
}

pub fn dock_clip(clusters: &[(Cluster, RectF)]) -> Option<(Key, RectF)> {
    clusters.iter().find(|(c, _)| *c == Cluster::Apps)
        .map(|(_, rect)| (Key::of("dock"), *rect))
}

pub fn near_bar(frames: &[Frame<Action>], x: f32, y: f32) -> bool {
    let Some(strip) = frames.first().filter(|f| f.id == Key::of(BAR_SPACE[2])) else { return false };
    let r = strip.rect;
    x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h
}

fn blank_area(cx: &Cx, mut n: Node<Action>) -> Node<Action> {
    use pilune_core::config::BlankAction;
    let bar = &cx.app.config.bar;
    n = n.on(Gesture::Right, Action::Open(Place::Menu(Menu::Windows)));
    if bar.double_click != BlankAction::None {
        n = n.on(Gesture::Double, Action::BlankBar(false));
    }
    if bar.middle_click != BlankAction::None {
        n = n.on(Gesture::Middle, Action::BlankBar(true));
    }
    if bar.wheel { n = n.wheel(view::bar_wheel); }
    n
}

/// Chỗ của `r` khi đã trượt hẳn ra ngoài mép màn hình.
fn beyond(cx: &Cx, r: RectF) -> RectF {
    RectF { y: if cx.below() { cx.screen_h() + 4.0 } else { -r.h - 4.0 }, ..r }
}

/// Nền và góc bo của nút gốc chuyển sang cho khung, để khung tự co giãn mà không phải vẽ lại.
fn lift(content: &mut Node<Action>) -> (Fill, f32) {
    let radius = std::mem::take(&mut content.radius);
    (content.fill.take().unwrap_or(CLEAR), radius)
}

fn centered(screen_w: f32, y: f32, (w, h): (f32, f32)) -> RectF {
    RectF { x: (screen_w - w) * 0.5, y, w, h }
}

fn cluster_key(c: Cluster) -> Key {
    Key::at("cluster", c.id())
}

/// Nơi đang mở trên màn hình này.
fn open_place<'a>(cx: &Cx<'a>) -> Option<&'a Place> {
    cx.app.open.as_ref().filter(|o| o.monitor == cx.monitor).map(|o| &o.place)
}

pub fn tucked_strip(cx: &Cx, screen_w: f32) -> Frame<Action> {
    let mut strip = edge_strip(cx, screen_w, true);
    (strip.enter, strip.leave) = (Some(Action::BarNear(true)), Some(Action::BarNear(false)));
    strip
}

/// Bề ngang vùng vuốt mép Lumina, ngay quanh viên thuốc. Hai góc để trống cho nút cửa sổ (thu nhỏ, phóng to, đóng).
const LUMINA_ZONE: f32 = 420.0;

/// Bề ngang viên thuốc khi có agent đang chạy. Giữ cố định để viên thuốc không co giãn theo từng bước.
const LUMINA_AGENT_W: f32 = 330.0;

/// Bề ngang tối đa của viên thuốc khi có nhạc, và của câu hát trên bản nhỏ.
const LUMINA_SONG_W: f32 = 370.0;
const TINY_SONG_W: f32 = 200.0;

/// Vùng vuốt mép Lumina: mép trái và bề ngang.
pub fn lumina_zone(screen_w: f32) -> (f32, f32) {
    let w = LUMINA_ZONE.min(screen_w);
    ((screen_w - w) * 0.5, w)
}

/// Nhích khung sang bên cho khỏi đè nút cửa sổ. Khung to ra thì vẫn ở cùng một phía và chứa trọn khung nhỏ, nên
/// viên thuốc mở rộng dưới chuột không trượt khỏi chuột.
fn clear_of_captions(cx: &Cx, r: RectF) -> RectF {
    match cx.app.capsule_room(cx.monitor) {
        Some((a, b)) => RectF { x: r.x.min(b - r.w).max(a), ..r },
        None => r,
    }
}

/// Viên thuốc lúc không có agent nào.
fn idle_capsule(cx: &Cx, arrow: &'static str) -> Node<Action> {
    let accent = cx.theme().accent;
    let mut kids = match capsule_clock(cx, 11.5) {
        Some(clock) => vec![clock, text(pilune_core::fmt::date(&cx.app.clock), 11.5, 500).color(WHITE.alpha(0.7))],
        None => vec![
            row([]).size(7.0, 7.0).radius(3.5).bg(accent),
            text(t!("Pilune · Ấn hoặc vuốt mép", "Pilune · Click or swipe edge"), 11.5, 600).color(WHITE.alpha(0.92)),
        ],
    };
    kids.extend(unseen_bell(cx, 11.5));
    kids.push(icon(arrow, 12.0).color(accent));
    row(kids).gap(7.0)
}

/// Taskbar của Windows đã ẩn thì lúc thanh thu lại không còn đồng hồ nào khác trên màn hình.
fn capsule_clock(cx: &Cx, size: f32) -> Option<Node<Action>> {
    let c = &cx.app.clock;
    (!cx.app.taskbar_shown).then(|| text(format!("{:02}:{:02}", c.hour, c.minute), size, 600).color(WHITE))
}

/// Thông báo đã lướt qua mà bạn chưa xem. Bấm vào thì mở danh sách.
fn unseen_bell(cx: &Cx, size: f32) -> Option<Node<Action>> {
    let n = cx.app.unseen_notices(cx.monitor);
    let accent = cx.theme().accent;
    (n > 0).then(|| {
        row([icon("f-alert", size + 1.0).color(accent), text(if n > 9 { "9+".into() } else { n.to_string() }, size, 600).color(accent)])
            .gap(2.0)
            .button(tf!("{n} thông báo chưa xem", "{n} unseen notifications"), Action::Open(Place::Panel(pilune_core::msg::Page::Notices)))
            .on(Gesture::Right, Action::NoticesRead)
    })
}

fn capsule_side(cx: &Cx, size: f32) -> Vec<Node<Action>> {
    capsule_clock(cx, size).into_iter().chain(unseen_bell(cx, size)).collect()
}

/// Câu đang hát, chưa có lời thì tên bài và ca sĩ. Bề rộng lấy theo câu dài thường gặp của bài, nên viên thuốc không
/// co giãn theo từng câu.
fn song_line(cx: &Cx, m: &Media, size: f32, max: f32) -> Node<Action> {
    let name = match (m.title.trim(), m.artist.trim()) {
        (title, "") => title.to_owned(),
        (title, artist) => format!("{title} · {artist}"),
    };
    let need = |s: &str| layout(cx.ink, &view::ellipsis(s, size, 600), f32::INFINITY, 23.0).rect.w.ceil() + 1.0;
    let side = size + 2.5;
    let max = max - side - size * 0.5;
    let w = cx.app.lyric_for_width().map_or_else(|| need(&name), |l| need(l).max(max * 0.6)).min(max);
    let line = cx.app.current_lyric().unwrap_or(&name);
    // Câu dài hơn thường lệ thì nhỏ chữ một chút trước khi phải cắt.
    let size_now = size * (w / need(line)).clamp(0.85, 1.0);
    let cover = match m.cover.as_ref().or_else(|| cx.app.current_cover()) {
        Some(p) => pic(p, side, side).radius(side * 0.25),
        None => row([text("♪", size, 600).color(MUTED)]).size(side, side).center(),
    };
    let (label, page) = if cx.app.lyrics_found() { (t!("Lời bài hát", "Lyrics"), Page::Lyrics) } else { (t!("Bài đang phát", "Now playing"), Page::Home) };
    row([cover, view::ellipsis(line, size_now, 600).color(WHITE).w(Len::Px(w)).key(Key::of("lumina-song"), Motion::Roll)])
        .gap(size * 0.5)
        .button(label, Action::Open(Place::Panel(page)))
}

/// Viên thuốc đủ chữ khi đang có nhạc. Agent đang chạy thu còn logo, thời gian và số agent khác.
fn song_capsule(cx: &Cx, m: &Media, agent: Option<(&Agent, usize)>, arrow: &'static str, h: f32) -> Node<Action> {
    let mut after = Vec::new();
    if let Some((a, others)) = agent {
        after.push(
            row([view::agent_logo(a, 13.0), text(ran_for(cx, a), 11.5, 600).color(WHITE.alpha(0.78))])
                .gap(4.0)
                .button(tf!("Mở cửa sổ của {}", "Open {}'s window", a.name), Action::AgentClick(a.id.clone())),
        );
        if others > 0 {
            after.push(
                text(format!("+{others}"), 11.5, 600).color(MUTED)
                    .button(t!("Xem mọi AI đang chạy", "See every running agent"), Action::Open(Place::Panel(Page::Agents))),
            );
        }
    }
    after.extend(unseen_bell(cx, 11.5));
    after.push(expand_arrow(cx, arrow, h));
    let mut kids: Vec<_> = capsule_clock(cx, 11.5).into_iter().collect();
    let used: f32 = kids.iter().chain(&after).map(|n| layout(cx.ink, n, f32::INFINITY, h).rect.w + 8.0).sum();
    kids.push(song_line(cx, m, 11.5, LUMINA_SONG_W - 17.0 - used));
    kids.extend(after);
    row(kids).gap(8.0).pad(11.0, 0.0, 6.0, 0.0)
}

fn expand_arrow(cx: &Cx, arrow: &'static str, h: f32) -> Node<Action> {
    row([icon(arrow, 12.0).color(cx.theme().accent)])
        .size(18.0, h)
        .center()
        .button(t!("Bung thanh (giữ mở)", "Open the bar (pinned)"), Action::BarPinOpen)
}

/// Agent đã chạy được bao lâu, viết ngắn.
fn ran_for(cx: &Cx, a: &Agent) -> String {
    match (cx.app.unix() - a.since) / 60 {
        ..=0 => t!("vừa chạy", "just started").into(),
        m @ 1..=59 => tf!("{m} phút", "{m} min"),
        m => tf!("{} giờ", "{} hr", m / 60),
    }
}

/// Viên thuốc nhỏ khi có cửa sổ bên dưới: chỉ vài chữ, rê chuột vào mới mở đủ.
fn tiny_capsule(cx: &Cx, song: Option<&Media>, agent: Option<(&Agent, usize)>, arrow: &'static str) -> Node<Action> {
    let accent = cx.theme().accent;
    let clock = capsule_clock(cx, 9.5);
    let bell = unseen_bell(cx, 9.5);
    if let Some(m) = song {
        let mut kids: Vec<_> = clock.into_iter().collect();
        kids.push(song_line(cx, m, 9.5, TINY_SONG_W));
        if let Some((a, others)) = agent {
            kids.push(view::agent_logo(a, 10.0));
            if others > 0 { kids.push(text(format!("+{others}"), 9.5, 600).color(accent)); }
        }
        kids.extend(bell);
        return row(kids).gap(5.0);
    }
    let Some((a, others)) = agent else {
        let mut kids: Vec<_> = clock.into_iter().chain(bell).collect();
        if kids.is_empty() { kids.push(icon(arrow, 10.0).color(accent)); }
        return row(kids).gap(5.0);
    };
    let say = |s: String, c: Color| text(s, 9.5, 600).color(c);
    let mut kids: Vec<_> = clock.into_iter().collect();
    kids.push(view::agent_logo(a, 10.0));
    let done = cx.app.just_done().count();
    let finished = matches!(a.state, AgentState::Done | AgentState::Failed);
    kids.push(match a.state {
        AgentState::Done if done > 1 => say(tf!("{done} xong", "{done} done"), OK),
        AgentState::Done => say(t!("xong", "done").into(), OK),
        AgentState::Failed => say(t!("lỗi", "failed").into(), BAD),
        _ => say(ran_for(cx, a), WHITE.alpha(0.92)),
    });
    // "xong +4" dễ đọc thành bốn cái đã xong, nên nói rõ là đang chạy.
    if others > 0 {
        kids.push(if finished { say(tf!("{others} chạy", "{others} running"), WHITE.alpha(0.7)) } else { say(format!("+{others}"), accent) });
    }
    kids.extend(bell);
    row(kids).gap(4.0)
}

/// Các khung khi thanh đang thu gọn: ở chế độ Lumina hiện dải cảm biến vuốt mép + nút viên thuốc nổi có thanh tiến độ ánh sáng.
pub fn tucked_frames(cx: &Cx, screen_w: f32) -> Vec<Frame<Action>> {
    if !cx.app.config.bar.lumina_reveal {
        return vec![tucked_strip(cx, screen_w)];
    }
    let (zone_x, zone_w) = lumina_zone(screen_w);
    let mut sensor = edge_strip(cx, zone_w, true);
    sensor.rect.x = zone_x;
    // Dải cảm biến cũng chừa cụm nút ra, để rê lên nút ✕ không làm viên thuốc mở rộng.
    if let Some((a, b)) = cx.app.capsule_room(cx.monitor) {
        let (left, right) = (zone_x.max(a), (zone_x + zone_w).min(b));
        if right > left { (sensor.rect.x, sensor.rect.w) = (left, right - left); }
    }
    sensor.enter = Some(Action::LuminaWake(true));
    sensor.leave = Some(Action::LuminaWake(false));
    // Pill đang báo tin ở đúng chỗ này, viên thuốc nhường cho tới khi tin hết giờ.
    if cx.app.pill_speaks() && !cx.apart() {
        return vec![sensor];
    }

    let charge = cx.app.reveal_charge_on(cx.monitor).min(100);
    // Pill đã nằm ở mép đối diện thì ẩn hẳn viên thuốc nổi trên thanh lúc nghỉ; chỉ hiện khi đang vuốt mép.
    if cx.apart() && charge == 0 {
        return vec![sensor];
    }
    let t_raw = f32::from(charge) / 100.0;
    let ease = t_raw * t_raw * (3.0 - 2.0 * t_raw);
    let agent = cx.app.agent_shown();
    let small = charge == 0 && cx.app.capsule_small(cx.monitor);
    let arrow = if cx.below() { "f-chevron-up" } else { "f-chevron-down" };
    let song = cx.app.capsule_song();
    let tiny = small.then(|| tiny_capsule(cx, song, agent, arrow));
    let rest = match (&tiny, agent) {
        // Bản nhỏ rộng vừa đủ chữ, để chắn ít tab nhất.
        (Some(n), _) => (layout(cx.ink, n, f32::INFINITY, 13.0).rect.w + 18.0).max(44.0).ceil(),
        (None, _) if let Some(m) = song => layout(cx.ink, &song_capsule(cx, m, agent, arrow, 23.0), f32::INFINITY, 23.0).rect.w.ceil(),
        // Bản đủ chữ co theo nội dung, tính theo nấc để đổi bước không làm nó giật rộng hẹp liên tục.
        (None, Some((a, others))) => {
            let kids = row(view::pill::agent_status(cx, a, others, 11.5)).gap(8.0);
            let need = layout(cx.ink, &kids, f32::INFINITY, 23.0).rect.w + 11.0 + 8.0 + 18.0 + 6.0;
            let side: f32 = capsule_side(cx, 11.5).iter().map(|n| layout(cx.ink, n, f32::INFINITY, 23.0).rect.w + 8.0).sum();
            (((need + side) / 30.0).ceil() * 30.0).clamp(180.0, LUMINA_AGENT_W + if side > 0.0 { 40.0 } else { 0.0 })
        }
        (None, None) => (layout(cx.ink, &idle_capsule(cx, arrow), f32::INFINITY, 23.0).rect.w + 24.0).ceil(),
    };
    let w = rest + (316.0_f32.max(rest) - rest) * ease;
    // Dòng chữ trên tab trình duyệt bắt đầu ở khoảng 13 px, bản nhỏ dừng trước chỗ đó.
    let (h, y) = if small { (13.0, 0.0) } else { (23.0 + 10.0 * ease, 3.0 + 8.0 * ease) };
    let rect = at_edge(cx, clear_of_captions(cx, centered(screen_w, y, (w, h))));

    let theme = cx.theme();
    let accent = theme.accent;

    let inner = if let Some(tiny) = tiny {
        tiny.size(w, h).center()
    } else if charge == 0 && let Some(m) = song {
        song_capsule(cx, m, agent, arrow, h).size(w, h).center()
    } else if charge == 0 && let Some((agent, others)) = agent {
        let mut kids = view::pill::agent_status(cx, agent, others, 11.5);
        // Phần chữ chiếm chỗ còn lại và tự cắt bớt, để mũi tên luôn nằm ở mép phải.
        let main = kids.remove(0).grow();
        kids.insert(0, main);
        kids.extend(unseen_bell(cx, 11.5));
        kids.splice(0..0, capsule_clock(cx, 11.5));
        kids.push(expand_arrow(cx, arrow, h));
        row(kids).gap(8.0).size(w, h).pad(11.0, 0.0, 6.0, 0.0).center()
    } else if charge == 0 {
        idle_capsule(cx, arrow).size(w, h).center()
    } else {
        let track_w = (w - 28.0).max(40.0);
        let fill_w = (track_w * ease).clamp(8.0, track_w);
        let bar_track = stack([
            row([]).size(track_w, 4.5).radius(2.25).bg(WHITE.alpha(0.14)),
            row([]).size(fill_w, 4.5).radius(2.25).bg(accent),
        ])
        .size(track_w, 4.5)
        .justify(Align::Start)
        .align(Align::Center);
        let label = format!("{} · {}%", t!("Vuốt thêm để mở", "Keep swiping to reveal"), charge);
        col([
            row([
                icon(arrow, 11.5).color(accent),
                text(label, 11.0, 600).color(WHITE.alpha(0.95)),
            ])
            .gap(5.0)
            .center(),
            bar_track,
        ])
        .gap(3.5)
        .size(w, h)
        .center()
    };

    let rim = shape(
        UiShape::Edge {
            width: if charge > 0 { 1.5 } else { 1.0 },
            value: 1.0,
            color: accent.alpha(0.38 + 0.52 * ease),
        },
        Len::Px(w),
        Len::Px(h),
    )
    .radius(h * 0.5);

    // Có nhạc thì phần của agent là nút riêng bên trong, bấm chỗ trống là bung thanh.
    let agent = agent.filter(|_| song.is_none());
    let capsule_body = stack([inner, rim])
        .size(w, h)
        .radius(h * 0.5)
        .hover(accent.alpha(0.24))
        .button(
            if agent.is_some() { t!("Mở cửa sổ của AI này", "Open this agent's window") }
            else { t!("Bấm để bung thanh (giữ mở)", "Click to bloom bar (pin open)") },
            agent.map_or(Action::BarPinOpen, |(a, _)| Action::AgentClick(a.id.clone())),
        )
        .on(Gesture::Right, Action::Open(Place::Menu(Menu::Pill)));

    let away = beyond(cx, rect);
    let fill = pill_fill(
        cx,
        Fill::Fade(vec![
            (0.0, theme.top.alpha(0.92)),
            (1.0, theme.deep.alpha(0.96)),
        ]),
    );
    let shadow = if cx.app.config.pill.opacity < 20 {
        Shadow::None
    } else if charge > 20 {
        Shadow::Large
    } else {
        Shadow::Small
    };
    let capsule = Frame {
        fill,
        radius: [h * 0.5; 4],
        shadow,
        from: Some(away),
        into: Some(away),
        enter: Some(Action::LuminaWake(true)),
        leave: Some(Action::LuminaWake(false)),
        ..frame(Key::of("lumina-trigger"), rect, capsule_body)
    };

    vec![sensor, capsule]
}

/// Các khung của cửa sổ thanh, và chỗ của từng cụm.
pub fn bar(cx: &Cx, screen_w: f32) -> (Vec<Frame<Action>>, Vec<(Cluster, RectF)>) {
    // Pill bung ra tới đâu thì các cụm hai bên dạt ra tới đó.
    let pill_w = match open_place(cx) {
        _ if cx.apart() => 0.0,
        Some(Place::Panel(_)) => view::PANEL_W,
        Some(Place::Chat) => view::ask::width(cx),
        Some(Place::Start) => view::start_width(cx),
        _ => layout(cx.ink, &view::pill(cx), screen_w, 100.0).rect.w,
    };
    let cap = view::apps_limit(cx, screen_w, pill_w);
    let sized = Cx { apps_cap: Some(cap), ..*cx };
    let dock = view::dock_pointer(&sized, screen_w, pill_w);
    let cx = &Cx { pointer: dock.map(|d| d.0), zoom: dock.map_or(sized.zoom, |d| d.1), ..sized };
    let mut places = view::bar(cx, screen_w, pill_w);
    let mut zones = vec![];
    let carried = cx.app.sorting.as_ref().filter(|s| s.bar == Some(cx.monitor));
    if let Some(s) = carried {
        let (y, h) = places.last().map_or((0.0, 0.0), |p| (p.1.y, p.1.h));
        let c = Cluster::of(s.id);
        // Bên trái không còn cụm nào thì vẫn có chỗ để thả về.
        let left = (screen_w - pill_w) * 0.5;
        if !cx.apart() && !places.iter().any(|p| p.0 != Cluster::Walls && p.1.x < left) {
            let zone = at_edge(cx, RectF { x: left - 60.0, y, w: 46.0, h });
            zones.push(frame(Key::of("left-end"), zone, row([]).size(zone.w, h).sort(settings::LEFT_END, None)));
        }
        // Khi kéo cụm trạng thái khỏi góc phải, hoặc bên phải trống, đặt mốc góc phải để thả về.
        let right_edge = (screen_w + pill_w) * 0.5;
        let need_right_zone = (s.id == settings::STATUS_ID && cx.app.side_of(settings::STATUS_ID).is_some())
            || (!cx.apart() && !places.iter().any(|p| p.1.x >= right_edge));
        if need_right_zone {
            let x = (screen_w - EDGE - 72.0).max(right_edge + 14.0);
            let zone = at_edge(cx, RectF { x, y, w: (screen_w - EDGE - x).max(46.0), h });
            zones.push(frame(Key::of("right-end"), zone, row([]).size(zone.w, h).sort(settings::RIGHT_END, None)));
        }
        if !places.iter().any(|p| p.0 == c) {
            // Đã ra khỏi hàng, hoặc nơi định thả không đủ chỗ: cụm vẫn nằm dưới chuột.
            let w = layout(cx.ink, &view::cluster(cx, c), screen_w, h).rect.w;
            places.push((c, RectF { x: EDGE, y, w, h }));
        }
    }
    let mut frames = Vec::with_capacity(places.len() + 2);
    let tucked = cx.app.bar_tucked(cx.monitor);
    let hides = cx.app.config.bar.auto_hide.enabled() || tucked;
    if hides {
        if tucked {
            frames.extend(tucked_frames(cx, screen_w));
        } else {
            frames.push(edge_strip(cx, screen_w, false));
        }
    }
    let bar = &cx.app.config.bar;
    if !hides && !cx.notch() {
        // Up to the screen edge, so a pointer pushed against it still lands here.
        let rect = at_edge(cx, RectF { x: 0., y: 0., w: screen_w, h: cx.bar_gap() + cx.app.bar_height() });
        frames.push(frame(Key::of(BAR_SPACE[0]), rect, blank_area(cx, row([]).size(rect.w, rect.h))));
    }
    if cx.notch() && !tucked {
        let mut band = blank_area(cx, view::notch_bar(cx, screen_w));
        let rect = RectF { x: 0.0, y: 0.0, w: screen_w, h: layout(cx.ink, &band, screen_w, 100.0).rect.h };
        let rect = at_edge(cx, rect);
        let (fill, _) = lift(&mut band);
        let slide = slide_edge(cx, screen_w, rect);
        frames.push(Frame { fill: glass_fill(cx, fill), from: slide, into: slide, ..frame(Key::of("notch-band"), rect, band) });
    }
    let places: Vec<_> = places.into_iter().map(|(c, r)| (c, at_edge(cx, r))).collect();
    // Thanh đang ẩn vẫn cho biết chỗ của từng cụm, để thẻ mở bằng phím biết chảy ra từ đâu.
    for &(c, rect) in places.iter().filter(|_| !tucked) {
        let mut content = view::cluster(cx, c);
        let (fill, radius) = lift(&mut content);
        // Icon phóng to thò ra ngoài cụm, nên hàng icon có khung riêng nằm trên nền của cụm.
        let dock = (c == Cluster::Apps).then(|| {
            let icons = std::mem::replace(&mut content, view::movable(row([]), c.id()));
            let h = view::dock_height(cx);
            let y = if cx.below() { rect.y + rect.h - h } else { rect.y };
            let rect = RectF { y, h, ..rect };
            let follow = |x: Option<f32>| Action::Dock(x.map(|x| x as i32));
            frame(Key::of("dock"), rect, icons.h(Len::Px(rect.h)).follow(follow))
        });
        let away = carried.is_some_and(|s| s.away && s.id == c.id());
        let mut f = cluster_frame(cx, screen_w, c, rect, content, fill, radius);
        if away { f.opacity = 0.5; }
        frames.push(f);
        frames.extend(dock.map(|d| {
            let d_slide = slide_edge(cx, screen_w, d.rect);
            Frame { opacity: if away { 0.5 } else { 1.0 }, from: d_slide, into: d_slide, ..d }
        }));
    }
    if bar.desktop_corner && !tucked {
        let w = if cx.notch() { 8.0 } else { 14.0 };
        let h = cx.app.bar_height() + cx.bar_gap();
        let rect = at_edge(cx, RectF { x: screen_w - w, y: 0.0, w, h });
        let slide = slide_edge(cx, screen_w, rect);

        let action = Action::Widget(pilune_core::widget::Do::Machine(pilune_core::widget::machine::Do::ShowDesktop));
        let mut area = row([]).size(w, h).hover(WHITE.alpha(0.42)).button(t!("Hiện desktop", "Show desktop"), action);
        area.hover_width = Some(1.5);
        frames.push(Frame { from: slide, into: slide, ..frame(Key::of("desktop-corner"), rect, area) });
    }
    frames.extend(zones);
    if hides && !tucked {
        for f in &mut frames {
            (f.enter, f.leave) = (Some(Action::BarNear(true)), Some(Action::BarNear(false)));
        }
    }
    (frames, places)
}

fn cluster_frame(cx: &Cx, screen_w: f32, c: Cluster, rect: RectF, content: Node<Action>, fill: Fill, radius: f32) -> Frame<Action> {
    let slide = slide_edge(cx, screen_w, rect);
    decorate(cx, Frame {
        fill: glass_fill(cx, fill),
        radius: [radius; 4],
        shadow: if cx.notch() { Shadow::None } else { bar_shadow(cx) },
        from: slide,
        into: slide,
        ..frame(cluster_key(c), rect, content)
    }, !cx.notch())
}

/// Nếu cụm đổi bề rộng (ví dụ CPU lên 100%) thì cần tính lại cả hàng.
pub(crate) fn update_machine(cx: &Cx, screen_w: f32, bar: &pilune_ui::Win<Action>, cache: &mut [Frame<Action>]) -> bool {
    let c = Cluster::Machine;
    if !cx.app.cluster_enabled(cx.monitor, c.id()) || cx.app.bar_tucked(cx.monitor) {
        return true;
    }
    let Some(old) = cache.iter_mut().find(|f| f.id == cluster_key(c)) else { return false };
    let mut content = view::cluster(cx, c);
    if layout(cx.ink, &content, screen_w, old.rect.h).rect.w != old.rect.w {
        return false;
    }
    let (fill, radius) = lift(&mut content);
    let mut next = cluster_frame(cx, screen_w, c, old.rect, content, fill, radius);
    next.enter.clone_from(&old.enter);
    next.leave.clone_from(&old.leave);
    if *old != next {
        if !bar.replace_fixed(next.clone()) { return false; }
        *old = next;
    }
    true
}

/// Chỗ cho pill hiện lời bài hát. Các cụm hai bên to nhỏ vài pixel theo số liệu, nên chỉ đổi khi không còn đủ chỗ
/// hoặc dư ra hẳn, để pill khỏi co giãn liên tục.
pub fn steady_room(old: f32, room: f32) -> f32 {
    if (old..=old + 48.0).contains(&room) { old } else { ((room / 8.0).floor() * 8.0 - 8.0).max(view::LYRIC_W) }
}

/// Các khung của cửa sổ pill: pill, hoặc bảng chính khi đang mở trên màn hình này. Khung đầu là pill.
pub fn pill(cx: &Cx, screen_w: f32) -> Vec<Frame<Action>> {
    if cx.apart() && matches!(open_place(cx), Some(Place::Start)) {
        // Pill ở xa nút Windows, nên Start trượt lên từ thanh, còn pill nhường chỗ cho tới khi đóng.
        let y = cx.app.bar_height() + 8. + cx.bar_gap();
        let mut start = grown(cx, view::start(cx), screen_w, y);
        let away = beyond(cx, start.rect);
        (start.id, start.from, start.into) = (Key::of("start"), Some(away), Some(away));
        (start.enter, start.leave) = (Some(Action::PillEnter), Some(Action::PillLeave));
        return vec![start];
    }
    let cx = &cx.for_pill();
    if cx.app.pill_replaced(cx.monitor)
        && open_place(cx).is_none()
        && cx.app.terminal_alert.is_none()
    {
        return Vec::new();
    }
    if cx.app.pill_tucked(cx.monitor) && cx.app.terminal_alert.is_none() {
        // Thu lại còn một vạch sát mép: chạm vào là pill hiện ra, mà gần như không chắn gì của app bên dưới.
        let rect = at_edge(cx, centered(screen_w, 0.0, view::TUCKED));
        let handle = row([])
            .size(rect.w, rect.h)
            .button(t!("Hiện pill", "Show pill"), Action::PillClick)
            .on(Gesture::Right, Action::Open(Place::Menu(Menu::Pill)));
        return vec![Frame {
            fill: Fill::Color(BLACK.alpha(0.6)),
            radius: against_edge(cx, rect.h * 0.7),
            enter: Some(Action::PillEnter),
            leave: Some(Action::PillLeave),
            ..frame(Key::of("pill"), rect, handle)
        }];
    }
    let notch = cx.notch();
    let y = cx.bar_gap();
    // Thanh đang ẩn mà có cửa sổ bên dưới: tin nép sát mép cho khỏi đè xuống thanh địa chỉ.
    let over_window = cx.app.config.bar.lumina_reveal && !cx.apart() && cx.app.bar_tucked(cx.monitor) && cx.app.window_under_bar(cx.monitor);
    let news_y = if over_window { y.min(2.0) } else { y };
    let mut out = match open_place(cx) {
        Some(Place::Panel(page)) => vec![grown(cx, view::panel(cx, *page), screen_w, y)],
        Some(Place::Chat) => vec![grown(cx, view::ask::panel(cx), screen_w, y)],
        Some(Place::Start) => vec![grown(cx, view::start(cx), screen_w, y)],
        _ => {
            let mut body = view::pill_body(cx).wheel(view::bar_wheel);
            let size = layout(cx.ink, &body, screen_w, 100.0).rect;
            let rect = centered(screen_w, news_y, (size.w, size.h));
            let rect = at_edge(cx, if over_window { clear_of_captions(cx, rect) } else { rect });
            let (fill, radius) = lift(&mut body);
            let mut main = frame(Key::of("pill"), rect, body);
            let slide = slide_edge(cx, screen_w, rect);
            (main.from, main.into) = (slide, slide);
            if notch {
                (main.fill, main.radius) = (pill_fill(cx, Fill::Color(cx.theme().surface.notch)), against_edge(cx, view::NOTCH_RADIUS));
            } else {
                let shadow = if cx.app.config.pill.opacity < 20 { Shadow::None } else { bar_shadow(cx) };
                (main.fill, main.radius, main.shadow) = (pill_fill(cx, fill), [radius; 4], shadow);
            }
            let main = decorate(cx, main, !notch);
            let mut frames = vec![main];
            if notch && !cx.glass() {
                let (left, right) = view::shoulders(cx);
                let s = view::SHOULDER_SZ;
                let at = |x| at_edge(cx, RectF { x, y: 0.0, w: s, h: s });
                frames.push(frame(Key::of("shoulder-left"), at(rect.x - s), left));
                frames.push(frame(Key::of("shoulder-right"), at(rect.x + rect.w), right));
            }
            frames
        }
    };
    out[0].enter = Some(Action::PillEnter);
    out[0].leave = Some(Action::PillLeave);
    out
}

/// Pill đã giãn ra thành bảng chính hoặc Start.
fn grown(cx: &Cx, mut content: Node<Action>, screen_w: f32, y: f32) -> Frame<Action> {
    let max_w = if matches!(open_place(cx), Some(Place::Start)) {
        view::start_width(cx)
    } else {
        view::START_W
    };
    let size = layout(cx.ink, &content, max_w, f32::INFINITY).rect;
    let (_, _) = lift(&mut content);
    let r = view::PANEL_RAD;
    let (fill, radius) = if cx.notch() {
        (glass_fill(cx, Fill::Color(cx.theme().surface.notch)), against_edge(cx, r))
    } else {
        (glass_fill(cx, Fill::Down(vec![(0.0, cx.theme().top), (210.0, cx.theme().surface.bottom)])), [r; 4])
    };
    decorate(
        cx,
        Frame {
            fill,
            radius,
            shadow: Shadow::Large,
            ..frame(Key::of("pill"), at_edge(cx, centered(screen_w, y, (size.w, size.h))), content)
        },
        !cx.notch(),
    )
}

/// Cụm trên thanh mà thẻ này thuộc về.
pub fn home(c: &Card) -> Cluster {
    match c {
        Card::Machine(_) => Cluster::Machine,
        Card::Quota => Cluster::Quota,
        Card::Tray | Card::Control(_) => Cluster::Status,
        Card::Windows(_) | Card::Group(_) => Cluster::Apps,
        Card::Project => Cluster::Project,
        Card::GitHub => Cluster::GitHub,
        Card::Walls(_) => Cluster::Walls,
        Card::Widget(id) => Cluster::Widget(id),
    }
}

/// Vẫn là thẻ đang mở, chỉ đổi trang hay số liệu. Khi đó thẻ giữ chỗ cũ dù cụm trên thanh có xê dịch.
pub fn same_spot(a: &Place, b: &Place) -> bool {
    match (a, b) {
        (Place::Card(Card::Windows(a)), Place::Card(Card::Windows(b))) => a == b,
        (Place::Card(Card::Group(a)), Place::Card(Card::Group(b))) => a == b,
        (Place::Card(Card::Widget(a)), Place::Card(Card::Widget(b))) => a == b,
        (Place::Card(a), Place::Card(b)) => std::mem::discriminant(a) == std::mem::discriminant(b),
        _ => a == b,
    }
}

/// Khung của thẻ hoặc menu, chảy ra từ `anchor` và nằm trọn trong màn hình.
pub fn pop(cx: &Cx, place: &Place, screen_w: f32, anchor: RectF) -> Option<Frame<Action>> {
    // Pill và thanh ở hai mép khác nhau thì thẻ đi theo thứ nó chảy ra.
    let low = anchor.y + anchor.h * 0.5 > cx.screen_h() * 0.5;
    let cx = &Cx { below: if cx.apart() { low } else { cx.below }, ..*cx };
    let (id, mut content, grows) = match place {
        Place::Card(c) => {
            let key = match c {
                // Lướt sang app hoặc nhóm khác thì nội dung mờ chéo sang nhau.
                Card::Windows(id) if !id.is_empty() => Key::at("card", id.as_str()),
                Card::Group(i) => Key::at("card-group", *i),
                Card::Machine(_) => Key::at("card", "machine"),
                Card::Quota => Key::at("card", "quota"),
                Card::Tray => Key::at("card", "tray"),
                Card::Windows(_) => Key::at("card", "windows"),
                Card::Control(_) => Key::at("card", "control"),
                Card::Project => Key::at("card", "project"),
                Card::GitHub => Key::at("card", "github"),
                Card::Walls(_) => Key::at("card", "walls"),
                Card::Widget(id) => Key::at("card", id),
            };
            // Cùng một khung cho mọi thẻ, nên bấm sang cụm khác thì thẻ trượt sang và mờ chéo nội dung.
            ("card", view::card(cx, c).key(key, Motion::Slide), true)
        }
        Place::Menu(m) => {
            let key = match m {
                Menu::App(id) | Menu::StartApp(id) => Key::at("menu", id.as_str()),
                Menu::Group(i) => Key::at("menu-group", *i),
                Menu::Pill => Key::at("menu", ""),
                Menu::Windows => Key::at("menu", "windows"),
                Menu::Cluster(id) | Menu::StatusIcon(id) => Key::at("menu", id),
                Menu::Tray(_) => Key::at("menu", "tray"),
            };
            ("menu", view::menu(cx, m).key(key, Motion::Slide), false)
        }
        Place::Panel(_) | Place::Chat | Place::Start => return None,
    };
    let previewing = matches!(place, Place::Card(Card::Windows(id)) if !id.is_empty())
        || matches!(place, Place::Card(Card::Group(_)));
    let room = if previewing { screen_w - 2.0 * EDGE } else { 440.0 };
    let size = layout(cx.ink, &content, room, f32::INFINITY).rect;
    let (fill, radius) = lift(&mut content);
    let x = (anchor.x + (anchor.w - size.w) * 0.5).clamp(EDGE, (screen_w - EDGE - size.w).max(EDGE));
    let y = match place {
        // Menu của app trong Start nằm sát ô của app đó.
        Place::Menu(Menu::StartApp(_)) => {
            (anchor.y + anchor.h - 12.0).min(cx.screen_h() - EDGE - size.h).max(EDGE)
        }
        // Dưới một icon trên Dock thì chừa chỗ cho icon phóng to.
        Place::Card(Card::Windows(_) | Card::Group(_)) | Place::Menu(Menu::App(_) | Menu::Group(_)) => {
            view::dock_height(cx) + cx.bar_gap()
        }
        _ => cx.app.bar_height() + 8. + cx.bar_gap(),
    };
    let rect = RectF { x, y, w: size.w, h: size.h };
    let in_start = matches!(place, Place::Menu(Menu::StartApp(_)));
    Some(decorate(
        cx,
        Frame {
            enter: previewing.then_some(Action::PreviewEnter),
            leave: previewing.then_some(Action::PreviewLeave),
            fill: glass_fill(cx, fill),
            radius: [radius; 4],
            shadow: Shadow::Large,
            from: grows.then_some(anchor),
            into: grows.then_some(anchor),
            ..frame(Key::of(id), if in_start { rect } else { at_edge(cx, rect) }, content)
        },
        true,
    ))
}

/// Khung Alt+Tab, giữa mép trên màn hình, kể cả khi thanh ở dưới.
pub fn switch(cx: &Cx, screen_w: f32) -> Frame<Action> {
    // Chừa chỗ cho bóng để bảng không lấn sang màn hình chạy trên GPU khác.
    let margin = Shadow::Large.margin();
    let room = screen_w - (2.0 * EDGE).max(margin[0] + margin[2]);
    let mut content = view::switch(cx, room);
    let size = layout(cx.ink, &content, room, f32::INFINITY).rect;
    let (fill, radius) = lift(&mut content);
    decorate(
        cx,
        Frame {
            fill: glass_fill(cx, fill),
            radius: [radius; 4],
            shadow: Shadow::Large,
            ..frame(Key::of("switch"), centered(screen_w, 10.0, (size.w, size.h)), content)
        },
        true,
    )
}

/// Khung duy nhất của cửa sổ Cài đặt. Bóng và góc bo do Windows lo.
pub fn settings(cx: &Cx, s: &pilune_core::settings::Settings) -> Frame<Action> {
    let mut content = view::settings::settings(cx, s);
    let (fill, _) = lift(&mut content);
    let (w, h) = view::settings::window_size(cx);
    decorate(cx, Frame { fill, ..frame(Key::of("settings"), RectF { x: 0.0, y: 0.0, w, h }, content) }, false)
}

/// Khung duy nhất của cửa sổ Trình quản lý tác vụ. Bóng và góc bo do Windows lo.
pub fn taskmgr(cx: &Cx, tm: &pilune_core::taskmgr::TaskMgrState) -> Frame<Action> {
    let mut content = view::taskmgr::taskmgr(cx, tm);
    let (fill, _) = lift(&mut content);
    let (w, h) = view::taskmgr::window_size(cx);
    decorate(cx, Frame { fill, ..frame(Key::of("taskmgr"), RectF { x: 0.0, y: 0.0, w, h }, content) }, false)
}

/// Kính lúp lúc lấy màu.
pub fn loupe(rect: RectF, content: Node<Action>) -> Frame<Action> {
    frame(Key::of("loupe-frame"), rect, content)
}

/// Màu trong suốt vẫn là nền hợp lệ, dùng cho khung không có nền riêng.
pub fn is_clear(f: &Fill) -> bool {
    matches!(f, Fill::Color(Color { a, .. }) if *a == 0.0)
}
