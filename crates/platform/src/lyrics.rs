//! Hỏi lời bài hát từ `lrclib.net` với `User-Agent: Pilune`.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use pilune_core::artwork::{artist_matches, normalize};
use pilune_core::lyrics::{Lyrics, TrackKey, parse_lrc, parse_plain};
use pilune_core::msg::{Emit, Event};
use serde::Deserialize;

use crate::http::{self, Redirects, Reply, percent_encode};
use crate::worker;

const TIMEOUT: Duration = Duration::from_secs(8);
// Kết quả tìm một bài nổi tiếng kèm lời từng chữ của 20 bản đã dài hơn 600 KB.
const MAX_BODY: usize = 4 * 1024 * 1024;
const MAX_DURATION_DIFF_SECS: f64 = 3.0;
/// Dài hơn thì là tuyển tập, podcast hay buổi diễn, không đoán tên bài nữa.
const MAX_GUESS_SECS: u32 = 15 * 60;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LrcReply {
    artist_name: String,
    track_name: String,
    plain_lyrics: Option<String>,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    instrumental: bool,
    #[serde(default)]
    synced_lyrics: Option<String>,
}

pub struct LyricsSource {
    emit: Emit,
    seq: Arc<AtomicU64>,
    base_url: String,
}

impl LyricsSource {
    pub fn start(emit: Emit) -> Self {
        Self::with_base(emit, "https://lrclib.net")
    }

    pub fn with_base(emit: Emit, base_url: impl Into<String>) -> Self {
        Self { emit, seq: Arc::new(AtomicU64::new(0)), base_url: base_url.into() }
    }

    pub fn fetch(&self, key: TrackKey) {
        let ticket = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
        let seq = self.seq.clone();
        let emit = self.emit.clone();
        let base = self.base_url.clone();
        worker::aside(move || {
            let cancelled = || seq.load(Ordering::Relaxed) != ticket;
            if cancelled() { return; }
            let result = if crate::artwork::is_metered_network() {
                Err(io::Error::other("Mạng tính phí"))
            } else {
                lookup(&base, &key, cancelled)
            };
            if !cancelled() {
                emit(match result {
                    Ok(lyrics) => Event::Lyrics(key, lyrics),
                    Err(_) => Event::LyricsFailed(key),
                });
            }
        });
    }
}

/// Tìm lời khớp nhất từ một địa chỉ gốc LRCLIB (dùng được với server giả trong test).
pub fn fetch_from(base: &str, key: &TrackKey, cancelled: impl Fn() -> bool) -> Option<Lyrics> {
    lookup(base, key, cancelled).ok().flatten()
}

fn clean(s: &str) -> &str {
    let s = s.trim();
    let lower = s.to_ascii_lowercase();
    let end = [
        " (official video)",
        " (official music video)",
        " [official video]",
        " - topic",
        " (feat.",
        " feat.",
        " ft.",
        " featuring ",
    ]
    .iter()
    .filter_map(|pat| lower.find(pat))
    .min()
    .unwrap_or(s.len());
    s[..end].trim()
}

/// Chữ hay gắn quanh tên bài và tên kênh trên YouTube.
const NOISE: &[&str] = &[
    "official", "music", "video", "mv", "audio", "lyric", "lyrics", "visualizer", "visualiser", "hd", "hq", "4k", "full",
    "clip", "channel", "vevo", "topic", "vietsub", "engsub", "lời", "bài", "hát", "bản", "chính", "thức", "kênh",
];
/// Phải có một trong các chữ này thì phần đuôi mới chắc là chữ thừa. "Sound of Music" thì giữ nguyên.
const SURE_NOISE: &[&str] = &[
    "official", "mv", "audio", "lyric", "lyrics", "visualizer", "visualiser", "vevo", "topic", "vietsub", "engsub",
];
/// Bản khác của cùng một bài: nhịp khác nên lời của bản gốc không khớp.
const VERSIONS: &[&str] = &[
    "remix", "live", "cover", "acoustic", "karaoke", "instrumental", "beat", "slowed", "sped", "speed", "nightcore", "lofi", "mashup",
];

fn words(s: &str) -> Vec<String> {
    s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_owned).collect()
}

fn versions(s: &str) -> Vec<&'static str> {
    let words = words(s);
    VERSIONS.iter().copied().filter(|v| words.iter().any(|w| w == v)).collect()
}

/// Bỏ đuôi kiểu "Official Music Video". Cả chuỗi đều là chữ thừa thì trả chuỗi rỗng.
fn trim_noise(s: &str) -> &str {
    let s = s.trim();
    let (mut cut, mut sure) = (s, false);
    while let Some(last) = cut.split_whitespace().next_back() {
        let words = words(last);
        if !words.iter().all(|w| NOISE.contains(&w.as_str())) { break; }
        sure |= words.iter().any(|w| SURE_NOISE.contains(&w.as_str()));
        cut = cut[..cut.len() - last.len()].trim_end();
    }
    if sure { cut } else { s }
}

fn drop_groups(s: &str) -> String {
    let mut depth = 0_usize;
    s.chars().filter(|c| match c {
        '(' | '[' | '【' | '（' => { depth += 1; false }
        ')' | ']' | '】' | '）' => { depth = depth.saturating_sub(1); false }
        _ => depth == 0,
    }).collect()
}

/// Cách đọc một tên kiểu YouTube: "Ca sĩ - Tên bài (Official MV)", "TÊN BÀI | CA SĨ", kênh "Ca sĩ Official".
struct Guess {
    channel: String,
    parts: Vec<String>,
    versions: Vec<&'static str>,
}

impl Guess {
    fn new(key: &TrackKey) -> Self {
        let raw = key.artist.trim();
        let bare = raw.len().checked_sub(4).filter(|&at| at > 0 && raw.is_char_boundary(at) && raw[at..].eq_ignore_ascii_case("vevo"));
        let channel = match trim_noise(bare.map_or(raw, |at| &raw[..at])) {
            "" => raw,
            name => name,
        };
        let title = key.title.replace("M/V", "MV").replace(['–', '—'], "-").replace(" - ", "|");
        let mut parts: Vec<String> = drop_groups(&title)
            .split(['|', '｜'])
            .map(|p| trim_noise(p).to_owned())
            .filter(|p| !normalize(p).is_empty())
            .collect();
        parts.truncate(3);
        Self { channel: channel.into(), parts, versions: versions(&key.title) }
    }

    /// Các câu hỏi đáng thử, khác với câu đã hỏi bằng đúng tên Windows báo.
    fn asks(&self, asked: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut add = |s: String| {
            let same = |t: &str| normalize(t) == normalize(&s);
            if !same(asked) && !out.iter().any(|t| same(t)) { out.push(s); }
        };
        if let [a, b, ..] = self.parts.as_slice() { add(format!("{a} {b}")); }
        for p in &self.parts {
            if !same_artist(p, &self.channel) { add(format!("{} {p}", self.channel)); }
        }
        out.truncate(3);
        out
    }

    /// Tên bài là một phần, ca sĩ là phần khác hoặc là tên kênh.
    fn fits(&self, item: &LrcReply) -> bool {
        let track = normalize(&item.track_name);
        let by = |s: &str| same_artist(s, &item.artist_name);
        versions(&item.track_name) == self.versions
            && (self.parts.iter().enumerate().any(|(i, p)| {
                normalize(p) == track && (by(&self.channel) || self.parts.iter().enumerate().any(|(j, p)| i != j && by(p)))
            }) || (normalize(&self.parts.join(" ")) == track && (by(&self.channel) || self.parts.iter().any(|p| by(p)))))
    }
}

/// Tên kênh hay viết liền, "TaylorSwift" vẫn là Taylor Swift.
fn same_artist(a: &str, b: &str) -> bool {
    let joined = |s: &str| normalize(s).replace(' ', "");
    artist_matches(a, b) || (!joined(a).is_empty() && joined(a) == joined(b))
}

fn search(base: &str, query: &str) -> io::Result<Vec<LrcReply>> {
    let reply = http_get(&format!("{base}/api/search?{query}"))?;
    match reply.status {
        200 => Ok(serde_json::from_slice(&reply.body)?),
        404 => Ok(Vec::new()),
        _ => Err(io::Error::other("LRCLIB")),
    }
}

fn lookup(base: &str, key: &TrackKey, cancelled: impl Fn() -> bool) -> io::Result<Option<Lyrics>> {
    let base = base.trim_end_matches('/');
    let artist = clean(&key.artist);
    let title = clean(&key.title);
    if artist.is_empty() || title.is_empty() || cancelled() {
        return Ok(None);
    }
    let query = format!("artist_name={}&track_name={}", percent_encode(artist), percent_encode(title));
    let guess = Guess::new(key);
    let mut best: Option<((u8, f64), Lyrics)> = None;
    let consider = |item: LrcReply, best: &mut Option<((u8, f64), Lyrics)>| {
        let same = clean(&item.artist_name).to_lowercase() == artist.to_lowercase()
            && clean(&item.track_name).to_lowercase() == title.to_lowercase();
        if item.instrumental || !(same || guess.fits(&item)) {
            return false;
        }
        let diff = if key.duration_s == 0 {
            0.
        } else {
            let Some(d) = item.duration else { return false };
            (d - f64::from(key.duration_s)).abs()
        };
        // MV thường dài hơn bản thu nên mốc thời gian lệch. Chữ thì vẫn đúng, để đọc trong trang lời.
        let timed = diff <= MAX_DURATION_DIFF_SECS;
        let Some(lyrics) = item
            .synced_lyrics
            .as_deref()
            .filter(|_| timed)
            .map(parse_lrc)
            .filter(|l| l.lines.iter().any(|line| !line.text.is_empty()))
            .or_else(|| item.plain_lyrics.as_deref().and_then(parse_plain))
        else {
            return false;
        };
        let rank = (if !timed { 2 } else { u8::from(lyrics.plain) }, diff);
        if best.as_ref().is_none_or(|(r, _)| rank < *r) {
            *best = Some((rank, lyrics));
        }
        // /get có thể trả bản thu khác. Chỉ dừng sớm khi khớp tới giây làm tròn.
        rank.0 == 0 && rank.1 <= 0.5
    };
    if key.duration_s > 0 {
        let reply = http_get(&format!("{base}/api/get?{query}&duration={}", key.duration_s))?;
        match reply.status {
            200 => {
                let item: LrcReply = serde_json::from_slice(&reply.body)?;
                if item.instrumental {
                    return Ok(None);
                }
                if consider(item, &mut best) {
                    return Ok(best.map(|(_, l)| l));
                }
            }
            404 => {}
            _ => return Err(io::Error::other("LRCLIB")),
        }
    }
    if cancelled() {
        return Ok(None);
    }
    match search(base, &query) {
        Ok(items) => {
            for item in items {
                consider(item, &mut best);
            }
        }
        Err(e) if best.is_none() => return Err(e),
        Err(_) => {}
    }
    if (1..=MAX_GUESS_SECS).contains(&key.duration_s) {
        for ask in guess.asks(&format!("{artist} {title}")) {
            if cancelled() || best.as_ref().is_some_and(|(r, _)| r.0 == 0) {
                break;
            }
            match search(base, &format!("q={}", percent_encode(&ask))) {
                Ok(items) => {
                    for item in items {
                        consider(item, &mut best);
                    }
                }
                Err(e) if best.is_none() => return Err(e),
                Err(_) => break,
            }
        }
    }
    Ok(best.map(|(_, lyr)| lyr))
}

fn http_get(url: &str) -> io::Result<Reply> {
    http::send("GET", url, &[("User-Agent", "Pilune")], None, MAX_BODY, TIMEOUT, Redirects::Follow)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::thread;

    fn start_mock(responses: Vec<(u16, String)>) -> (String, mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            for (status, body) in responses {
                let Ok((mut s, _)) = listener.accept() else {
                    break;
                };
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                let _ = tx.send(String::from_utf8_lossy(&buf[..n]).into_owned());
                let reason = if status == 200 { "OK" } else { "Not Found" };
                let reply = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(reply.as_bytes());
            }
        });
        (format!("http://127.0.0.1:{port}"), rx)
    }

    /// Soi một bài thật: đặt `PILUNE_SONG` là `ca sĩ|tên bài|số giây`.
    #[test]
    #[ignore = "gọi lrclib.net thật"]
    fn real_song_reads_cleanly() {
        let song = std::env::var("PILUNE_SONG").unwrap();
        let part: Vec<_> = song.split('|').collect();
        let key = TrackKey { artist: part[0].into(), title: part[1].into(), duration_s: part[2].parse().unwrap() };
        let l = fetch_from("https://lrclib.net", &key, || false).expect("có lời");
        let long = l.lines.iter().map(|l| l.text.chars().count()).max().unwrap();
        println!("{} câu, dài nhất {long}, {} câu có mốc từng chữ, thường {}", l.lines.len(), l.lines.iter().filter(|l| !l.words.is_empty()).count(), l.plain);
        assert!(l.lines.iter().all(|l| !l.text.contains("{agent") && !l.text.contains("[0")) && long < 200);
    }

    #[test]
    fn percent_encode_escapes_vietnamese_and_reserved_chars() {
        assert_eq!(percent_encode("A & B+C"), "A%20%26%20B%2BC");
        assert_eq!(percent_encode("Đêm"), "%C4%90%C3%AAm");
    }

    #[test]
    fn fetch_uses_pilune_ua_and_get_endpoint_first() {
        let body = r#"{"artistName":"Ca sĩ","trackName":"Bài hát","duration":200.0,"instrumental":false,"syncedLyrics":"[00:10.00] Xin chào"}"#.into();
        let (base, rx) = start_mock(vec![(200, body)]);
        let key = TrackKey { title: "Bài hát".into(), artist: "Ca sĩ".into(), duration_s: 200 };

        let lyr = fetch_from(&base, &key, || false).expect("phải lấy được lời từ /api/get");
        assert_eq!(lyr.line_at(10_000), Some("Xin chào"));

        let req = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(req.starts_with("GET /api/get?"), "phải gọi /api/get trước: {req}");
        assert!(req.contains("duration=200"), "{req}");
        assert!(req.contains("User-Agent: Pilune\r\n"), "phải gửi User-Agent: Pilune: {req}");
    }

    #[test]
    fn fetch_falls_back_to_search_and_picks_synced_within_3_seconds() {
        let search_body = r#"[
            {"artistName":"Band","trackName":"Song","duration":205.0,"instrumental":false,"syncedLyrics":"[00:01.00] Lệch quá 3 giây"},
            {"artistName":"Band","trackName":"Song","duration":201.0,"instrumental":false,"syncedLyrics":null},
            {"artistName":"Band","trackName":"Song","duration":202.4,"instrumental":false,"syncedLyrics":"[00:05.00] Khớp gần đúng"},
            {"artistName":"Band","trackName":"Song","duration":200.5,"instrumental":false,"syncedLyrics":"[00:05.00] Khớp sát nhất"}
        ]"#.into();
        let (base, rx) = start_mock(vec![(404, "{}".into()), (200, search_body)]);
        let key = TrackKey { title: "Song".into(), artist: "Band".into(), duration_s: 200 };

        let lyr = fetch_from(&base, &key, || false).expect("phải tìm được bản khớp từ /api/search");
        assert_eq!(lyr.line_at(5_000), Some("Khớp sát nhất"));

        let req1 = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let req2 = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(req1.starts_with("GET /api/get?"));
        assert!(req2.starts_with("GET /api/search?"));
        assert!(req2.contains("User-Agent: Pilune\r\n"));
    }

    #[test]
    fn approximate_get_does_not_hide_a_better_synced_version() {
        let key = TrackKey { title: "Song".into(), artist: "Band".into(), duration_s: 200 };
        let near = r#"{"artistName":"Band","trackName":"Song","duration":202.5,"syncedLyrics":"[00:05]A"}"#;
        let exact = r#"[{"artistName":"Band","trackName":"Song","duration":200,"syncedLyrics":"[00:02]B"}]"#;
        let (url, _requests) = start_mock(vec![(200, near.into()), (200, exact.into())]);
        assert_eq!(fetch_from(&url, &key, || false).unwrap().line_at(2000), Some("B"));
    }

    #[test]
    fn strict_match_and_plain_fallback() {
        let key = TrackKey { title: "Song (Official Video)".into(), artist: "Band - Topic".into(), duration_s: 200 };
        let bad = r#"{"artistName":"Other","trackName":"Song","duration":200,"syncedLyrics":"[00:01]Sai"}"#;
        let plain = r#"{"artistName":"Band","trackName":"Song","duration":200,"plainLyrics":"A\nB"}"#;
        let good = r#"{"artistName":"Band feat. B","trackName":"Song","duration":203,"syncedLyrics":"[00:01]Đúng"}"#;
        for (get, list, timed) in [(bad, format!("[{plain},{bad}]"), false), (plain, format!("[{good}]"), true)] {
            let (base, rx) = start_mock(vec![(200, get.into()), (200, list)]);
            let lyr = lookup(&base, &key, || false).unwrap().unwrap();
            assert_eq!(lyr.plain, !timed);
            assert_eq!(lyr.line_at(1000), timed.then_some("Đúng"));
            assert!(rx.recv().unwrap().contains("artist_name=Band&track_name=Song&"));
        }
    }

    /// Tên kiểu YouTube: kênh không phải lúc nào cũng là ca sĩ, tên bài kèm đủ thứ chữ.
    #[test]
    fn youtube_titles_find_the_song() {
        let item = |artist: &str, track: &str, secs: u32, line: &str| {
            serde_json::json!({"artistName": artist, "trackName": track, "duration": secs, "plainLyrics": line, "syncedLyrics": format!("[00:01]{line}")})
        };
        let list = serde_json::json!([
            item("Người Khác", "Nơi Này Có Anh", 200, "sai ca sĩ"),
            item("Sơn Tùng M-TP", "Nơi Này Có Anh (Remix)", 200, "sai bản"),
            item("Sơn Tùng M-TP", "Lạc Trôi", 200, "sai bài"),
            item("Son Tung M-TP", "Nơi này có anh", 201, "đúng"),
        ]).to_string();
        for (channel, title) in [
            ("Sơn Tùng M-TP Official", "NƠI NÀY CÓ ANH | OFFICIAL MUSIC VIDEO | SƠN TÙNG M-TP"),
            ("Sơn Tùng M-TP Official", "Nơi Này Có Anh (Official MV)"),
            ("SonTungMTPVEVO", "Nơi Này Có Anh [4K]"),
            ("Lời Việt", "Sơn Tùng M-TP – Nơi Này Có Anh (Lyrics)"),
            ("Lời Việt", "Nơi Này Có Anh - Sơn Tùng M-TP Official Lyric Video"),
        ] {
            let key = TrackKey { title: title.into(), artist: channel.into(), duration_s: 200 };
            let (base, rx) = start_mock(vec![(404, "{}".into()), (200, "[]".into()), (200, list.clone())]);
            let lyr = lookup(&base, &key, || false).unwrap().unwrap_or_else(|| panic!("không ra: {channel} / {title}"));
            assert_eq!(lyr.line_at(1000), Some("đúng"), "{channel} / {title}");
            let asked: Vec<_> = rx.iter().collect();
            assert!(asked.len() == 3 && asked[2].starts_with("GET /api/search?q="), "{asked:?}");
        }
        // Bản remix trên YouTube không được nhận lời của bản gốc.
        let key = TrackKey { title: "Sơn Tùng M-TP - Nơi Này Có Anh (Remix)".into(), artist: "DJ".into(), duration_s: 200 };
        let (base, _rx) = start_mock(vec![(404, "{}".into()), (200, "[]".into()), (200, list.clone())]);
        assert_eq!(lookup(&base, &key, || false).unwrap().unwrap().line_at(1000), Some("sai bản"));
    }

    /// MV dài hơn bản thu thì vẫn có chữ để đọc, chỉ không chạy theo nhạc.
    #[test]
    fn a_longer_music_video_still_gets_plain_words() {
        let one = r#"{"artistName":"Band","trackName":"Song","duration":200,"plainLyrics":"A","syncedLyrics":"[00:01]A"}"#;
        let key = TrackKey { title: "Band - Song (Official Video)".into(), artist: "BandVEVO".into(), duration_s: 260 };
        let answers = [(404, "{}".to_owned()), (200, "[]".into())].into_iter().chain((0..3).map(|_| (200, format!("[{one}]")))).collect();
        let (base, rx) = start_mock(answers);
        let lyr = lookup(&base, &key, || false).unwrap().unwrap();
        assert!(lyr.plain && lyr.lines[0].text == "A" && lyr.line_at(1000).is_none());
        assert!(rx.try_iter().count() <= 5);
        // Tuyển tập hay podcast thì không đoán.
        let key = TrackKey { duration_s: 3600, ..key };
        let (base, _rx) = start_mock(vec![(404, "{}".into()), (200, "[]".into())]);
        assert_eq!(lookup(&base, &key, || false).unwrap(), None);
    }

    #[test]
    fn noise_is_trimmed_only_when_it_is_noise() {
        for (s, want) in [
            ("OFFICIAL MUSIC VIDEO", ""), ("IDK Official MV", "IDK"), ("Sound of Music", "Sound of Music"),
            ("Adele - Topic", "Adele"), ("Video Games", "Video Games"), ("Hát", "Hát"), ("Mây Lang Thang Official Channel", "Mây Lang Thang"),
        ] {
            assert_eq!(trim_noise(s), want, "{s}");
        }
        // Tên bình thường thì không hỏi thêm lần nào.
        let key = TrackKey { title: "IDK".into(), artist: "RPT MCK".into(), duration_s: 196 };
        assert!(Guess::new(&key).asks("RPT MCK IDK").is_empty());
    }

    #[test]
    fn errors_are_not_empty_lyrics() {
        let key = TrackKey { title: "M".into(), artist: "N".into(), duration_s: 180 };
        for status in [200, 429, 503] {
            let (base, _) = start_mock(vec![(status, "?!".into())]);
            assert!(lookup(&base, &key, || false).is_err());
        }
        let (base, _) = start_mock(vec![(404, "{}".into()), (404, "{}".into())]);
        assert_eq!(lookup(&base, &key, || false).unwrap(), None);
        assert!(lookup(&base, &key, || false).is_err());
    }
}
