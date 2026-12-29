//! Bàn làm việc nhúng: bo mạch đang cắm qua USB và các lượt build, nạp firmware đang chạy.
//!
//! Không bao giờ mở cổng COM. Mở cổng làm đổi chân DTR/RTS, tức là khởi động lại ESP32 giữa lúc đang nạp.

use crate::dev::{handle_start, norm_exe, open_proc, process_image, read_peb};
use pilune_core::{
    data::{Agent, AgentState, Board, Tool, Unix},
    t, tf,
};
use std::{
    collections::HashMap,
    mem::size_of,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
};
use windows::{
    Win32::{
        Devices::DeviceAndDriverInstallation::{CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW, CR_SUCCESS},
        Foundation::{ERROR_SUCCESS, HANDLE},
        System::{Diagnostics::ToolHelp::*, Registry::*, Threading::*},
        UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    },
    core::{HSTRING, PWSTR, w},
};

/// Mở màn hình serial của PlatformIO trong cửa sổ lệnh riêng. Chỉ chạy khi người dùng bấm, và là chương trình khác
/// mở cổng chứ không phải Pilune. Trả về `false` khi máy không có PlatformIO.
pub fn open_serial(com: &str) -> bool {
    let Some(home) = std::env::var_os("USERPROFILE").map(std::path::PathBuf::from) else { return false };
    let core = std::env::var_os("PLATFORMIO_CORE_DIR").map_or_else(|| home.join(".platformio"), Into::into);
    let pio = core.join("penv").join("Scripts").join("pio.exe");
    let Some(line) = serial_line(com, &pio.to_string_lossy()).filter(|_| pio.is_file()) else { return false };
    // Không dùng `Command`: nó truyền tay cầm nhập xuất của Pilune sang, mà PlatformIO đòi cửa sổ lệnh thật.
    let (line, home) = (HSTRING::from(line), HSTRING::from(home.as_path()));
    // SAFETY: Các chuỗi UTF-16 sống suốt lời gọi. Tên cổng đã được kiểm tra chỉ gồm COM và chữ số.
    unsafe { ShellExecuteW(None, w!("open"), w!("cmd.exe"), &line, &home, SW_SHOWNORMAL).0 as usize > 32 }
}

/// `/k` để cửa sổ còn đó khi cổng đang bận, người dùng đọc được lý do.
fn serial_line(com: &str, pio: &str) -> Option<String> {
    let number = com.strip_prefix("COM")?;
    if number.is_empty() || number.len() > 3 || !number.bytes().all(|b| b.is_ascii_digit()) || pio.contains(['"', '%', '&', '^']) {
        return None;
    }
    Some(format!("/k \"chcp 65001>nul & title Serial {com} & \"{pio}\" device monitor -p {com} -b {SERIAL_BAUD}\""))
}

/// Tốc độ mặc định của console ESP-IDF và Arduino cho ESP32.
const SERIAL_BAUD: u32 = 115_200;

/// Lệnh ngắn hơn mức này thì không đáng báo.
const WORTH_SECS: i64 = 6;
const KEEP_SECS: i64 = 30 * 60;
const KEEP: usize = 5;
/// Bo ESP32 nối USB thẳng tự biến mất rồi hiện lại khi khởi động lại. Vắng đủ số nhịp này mới coi là đã rút.
const GONE_POLLS: u8 = 3;
/// Mã thoát khi bấm Ctrl+C hoặc đóng cửa sổ lệnh: người dùng tự dừng, không phải lỗi.
const CTRL_C: u32 = 0xC000_013A;

const PROGRAMS: &[&str] = &[
    "pio", "platformio", "python", "python3", "pythonw", "esptool", "idf.py", "west", "cargo", "arduino-cli", "ninja", "cmake", "putty",
];

#[derive(Clone, Debug, Default, PartialEq)]
struct Call {
    /// Tên hiện ra, ví dụ "PlatformIO".
    name: &'static str,
    /// Việc đang làm. `None` khi chỉ là chương trình giữ cổng, ví dụ màn hình serial.
    work: Option<String>,
    com: Option<String>,
    dir: Option<String>,
}

struct Job {
    handle: OwnedHandle,
    agent: Agent,
}

#[derive(Default)]
pub(crate) struct Bench {
    calls: HashMap<u32, (Option<Call>, Unix)>,
    jobs: HashMap<u32, Job>,
    done: Vec<Agent>,
    coms: Vec<String>,
    recheck: u8,
    boards: Vec<(Board, u8)>,
}

impl Bench {
    /// Các lượt build đáng báo, và bo đang cắm.
    pub fn read(&mut self, now: Unix) -> (Vec<Agent>, Vec<Board>) {
        let procs = processes();
        self.calls.retain(|pid, _| procs.contains_key(pid));
        for (&pid, (_, exe)) in &procs {
            if PROGRAMS.contains(&norm_exe(exe).as_str()) {
                self.calls.entry(pid).or_insert_with(|| look(pid, now));
            }
        }
        for (&pid, (call, start)) in &self.calls {
            let Some(call) = call.as_ref().filter(|c| c.work.is_some()) else { continue };
            // PlatformIO, rustup và ESP-IDF đều gọi tiếp chính mình hoặc nhau. Chỉ tính tiến trình ngoài cùng.
            let inner = ancestors(pid, &procs).any(|p| self.calls.get(&p).is_some_and(|c| c.0.as_ref().is_some_and(|c| c.work.is_some())));
            if inner || self.jobs.contains_key(&pid) {
                continue;
            }
            if let Some(handle) = open_proc(PROCESS_QUERY_LIMITED_INFORMATION, pid) {
                self.jobs.insert(pid, Job { handle, agent: agent(pid, *start, call) });
            }
        }
        let ended: Vec<u32> = self.jobs.keys().copied().filter(|pid| !procs.contains_key(pid)).collect();
        for pid in ended {
            let Some(job) = self.jobs.remove(&pid) else { continue };
            let mut code = 0;
            // SAFETY: Giữ handle từ lúc tiến trình còn sống nên mã thoát vẫn đọc được và PID chưa bị dùng lại.
            let known = unsafe { GetExitCodeProcess(HANDLE(job.handle.as_raw_handle()), &mut code) }.is_ok();
            if known && let Some(a) = finished(job.agent, code, now) {
                self.done.push(a);
            }
        }
        self.done.retain(|a| now - a.since < KEEP_SECS);
        let extra = self.done.len().saturating_sub(KEEP);
        self.done.drain(..extra);

        let mut agents: Vec<Agent> =
            self.jobs.values().filter(|j| now - j.agent.since >= WORTH_SECS).map(|j| j.agent.clone()).chain(self.done.iter().cloned()).collect();
        agents.sort_by(|a, b| a.id.cmp(&b.id));
        (agents, self.read_boards())
    }

    fn read_boards(&mut self) -> Vec<Board> {
        let coms = serial_ports();
        if coms != self.coms {
            self.recheck = 2;
        }
        if self.recheck > 0 {
            self.recheck -= 1;
            let found = usb_boards(&coms);
            // Windows liệt kê cổng trước khi ghi xong thông tin thiết bị. Đọc lại thêm một nhịp cho chắc.
            self.coms = coms;
            settle(&mut self.boards, found);
        } else if self.boards.iter().any(|b| b.1 > 0) {
            let live = self.boards.iter().filter(|b| b.1 == 0).map(|b| b.0.clone()).collect();
            settle(&mut self.boards, live);
        }
        self.boards
            .iter()
            .map(|(b, _)| {
                let user = self.calls.values().filter_map(|c| c.0.as_ref()).find(|c| c.com.as_ref() == Some(&b.com));
                Board { user: user.map(|c| c.name.to_owned()).unwrap_or_default(), ..b.clone() }
            })
            .collect()
    }
}

fn settle(boards: &mut Vec<(Board, u8)>, found: Vec<Board>) {
    for (b, gone) in boards.iter_mut() {
        *gone = if found.iter().any(|f| f.com == b.com) { 0 } else { *gone + 1 };
    }
    boards.retain(|b| b.1 < GONE_POLLS);
    for f in found {
        match boards.iter_mut().find(|b| b.0.com == f.com) {
            Some(b) => b.0 = f,
            None => boards.push((f, 0)),
        }
    }
    boards.sort_by_key(|b| com_number(&b.0.com));
}

fn com_number(com: &str) -> u32 {
    com.trim_start_matches("COM").parse().unwrap_or(u32::MAX)
}

// ---- Build và nạp ----

fn agent(pid: u32, start: Unix, call: &Call) -> Agent {
    let project = call.dir.as_deref().map(last_part).unwrap_or_default().to_owned();
    let work = call.work.clone().unwrap_or_default();
    let step = call.com.as_ref().map_or_else(|| work.clone(), |com| format!("{work} · {com}"));
    Agent {
        id: format!("build:{pid}:{start}"),
        title: if project.is_empty() { work } else { format!("{work} · {project}") },
        project,
        tool: Tool::Other,
        name: call.name.into(),
        state: AgentState::Running,
        since: start,
        child: false,
        step,
    }
}

fn finished(mut a: Agent, code: u32, now: Unix) -> Option<Agent> {
    let took = now - a.since;
    if took < WORTH_SECS || code == CTRL_C {
        return None;
    }
    let (m, s) = (took / 60, took % 60);
    let time = if m > 0 { tf!("{m} phút {s} giây", "{m} min {s} sec") } else { tf!("{s} giây", "{s} sec") };
    a.title = format!("{} · {time}", a.title);
    a.state = if code == 0 { AgentState::Done } else { AgentState::Failed };
    a.step = String::new();
    a.since = now;
    Some(a)
}

fn look(pid: u32, now: Unix) -> (Option<Call>, Unix) {
    let read = || {
        let h = open_proc(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, pid)?;
        let raw = HANDLE(h.as_raw_handle());
        // FILETIME đếm từng 100 nano giây từ năm 1601.
        let start = (handle_start(raw)? / 10_000_000) as i64 - 11_644_473_600;
        let exe = norm_exe(last_part(&process_image(raw)?));
        let (cmd, cwd) = read_peb(raw, true)?;
        Some((parse(&exe, &split(&cmd), &cwd), start))
    };
    read().unwrap_or((None, now))
}

fn last_part(path: &str) -> &str {
    path.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or_default()
}

/// Tách dòng lệnh theo dấu cách, giữ nguyên phần trong ngoặc kép.
fn split(cmd: &str) -> Vec<String> {
    let (mut out, mut cur, mut quoted) = (Vec::new(), String::new(), false);
    for c in cmd.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn parse(exe: &str, words: &[String], cwd: &str) -> Option<Call> {
    let mut args = words.get(1..)?;
    let mut program = exe.to_owned();
    if exe.starts_with("python") {
        // `python -m platformio …` hoặc `python …/esptool.py …`
        let at = args.iter().position(|a| a == "-m" || !a.starts_with('-'))?;
        let at = if args[at] == "-m" { at + 1 } else { at };
        program = last_part(args.get(at)?).to_ascii_lowercase();
        args = &args[at + 1..];
    }
    let has = |names: &[&str]| args.iter().any(|a| names.contains(&a.as_str()));
    let value = |names: &[&str]| {
        args.iter().enumerate().find_map(|(i, a)| match a.split_once('=') {
            Some((k, v)) if names.contains(&k) => Some(v.to_owned()),
            _ if names.contains(&a.as_str()) => args.get(i + 1).cloned(),
            _ => None,
        })
    };
    let com = args.iter().map(|a| a.rsplit('=').next().unwrap_or(a).trim_start_matches("-P")).find(|a| is_com(a)).map(str::to_ascii_uppercase);
    let build = || t!("Build", "Building").to_owned();
    let flash = || t!("Nạp", "Flashing").to_owned();
    let with = |work: String, what: Option<String>| what.map_or(work.clone(), |w| format!("{work} {w}"));
    let mut dir = Some(cwd.to_owned());
    let (name, work) = match program.trim_end_matches(".py") {
        "pio" | "platformio" => {
            dir = value(&["-d", "--project-dir"]).filter(|d| d != ".").or(dir);
            let targets: Vec<&str> = args.windows(2).filter(|w| w[0] == "-t" || w[0] == "--target").map(|w| w[1].as_str()).collect();
            // `upload` rồi `monitor` thì chạy mãi, không có lúc xong để mà báo.
            let watch = has(&["monitor"]);
            let work = if watch || !has(&["run", "test"]) {
                None
            } else if targets.iter().any(|t| t.starts_with("upload") || *t == "program") {
                Some(flash())
            } else if targets.iter().any(|t| matches!(*t, "clean" | "fullclean" | "envdump" | "idedata")) {
                None
            } else if has(&["test"]) {
                Some(t!("Chạy test", "Testing").into())
            } else {
                Some(build())
            };
            ("PlatformIO", work.map(|w| with(w, value(&["-e", "--environment"]))))
        }
        "esptool" => {
            let work = if has(&["write_flash", "write-flash"]) {
                Some(with(flash(), value(&["--chip", "-c"]).filter(|c| c != "auto")))
            } else if has(&["erase_flash", "erase-flash"]) {
                Some(t!("Xoá flash", "Erasing flash").into())
            } else if has(&["read_flash", "read-flash"]) {
                Some(t!("Đọc flash", "Reading flash").into())
            } else {
                None
            };
            ("esptool", work)
        }
        "idf" | "west" => {
            dir = value(&["-C", "--project-dir"]).or(dir);
            let work = if has(&["monitor"]) {
                None
            } else if has(&["flash", "app-flash"]) {
                Some(flash())
            } else {
                has(&["build", "app"]).then(build)
            };
            (if program == "west" { "west" } else { "ESP-IDF" }, work)
        }
        "arduino-cli" => {
            let work = if has(&["upload", "-u", "--upload"]) { Some(flash()) } else { has(&["compile"]).then(build) };
            ("Arduino", work)
        }
        "cargo" => {
            // rust-analyzer tự gọi cargo sau mỗi lần lưu file, luôn kèm đầu ra JSON.
            let quiet = args.iter().any(|a| a.starts_with("--message-format"));
            let sub = args.iter().find(|a| !a.starts_with(['-', '+'])).map(String::as_str);
            let work = match sub {
                _ if quiet => None,
                Some("build" | "b" | "install") if has(&["--release", "-r"]) => Some(t!("Build release", "Building release").into()),
                Some("build" | "b" | "install") => Some(build()),
                Some("test" | "t" | "bench") => Some(t!("Chạy test", "Testing").into()),
                _ => None,
            };
            ("Cargo", work)
        }
        "ninja" => ("Ninja", Some(build())),
        "cmake" => ("CMake", has(&["--build"]).then(build)),
        "putty" => ("PuTTY", None),
        "serial.tools.miniterm" => ("miniterm", None),
        _ => return None,
    };
    (work.is_some() || com.is_some()).then_some(Call { name, work, com, dir })
}

fn is_com(s: &str) -> bool {
    s.get(..3).is_some_and(|p| p.eq_ignore_ascii_case("com")) && s.len() > 3 && s[3..].bytes().all(|b| b.is_ascii_digit())
}

type Procs = HashMap<u32, (u32, String)>;

fn processes() -> Procs {
    let mut out = HashMap::new();
    // SAFETY: Snapshot do `OwnedHandle` quản lý; đặt `dwSize` đúng chuẩn trước khi duyệt.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let _snap = OwnedHandle::from_raw_handle(snap.0);
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        while more {
            let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            out.insert(e.th32ProcessID, (e.th32ParentProcessID, String::from_utf16_lossy(&e.szExeFile[..len])));
            more = Process32NextW(snap, &mut e).is_ok();
        }
    }
    out
}

fn ancestors(pid: u32, procs: &Procs) -> impl Iterator<Item = u32> {
    // PID được dùng lại có thể tạo thành vòng, nên giới hạn số đời.
    std::iter::successors(Some(pid), |p| procs.get(p).map(|e| e.0).filter(|&up| up != 0)).skip(1).take(16)
}

// ---- Bo mạch ----

struct RegKey(HKEY);

impl RegKey {
    fn open(root: HKEY, path: &str) -> Option<Self> {
        let mut key = HKEY::default();
        // SAFETY: Đường dẫn còn sống suốt lời gọi, khoá mở ra do `RegKey` đóng.
        (unsafe { RegOpenKeyExW(root, &HSTRING::from(path), None, KEY_READ, &mut key) } == ERROR_SUCCESS).then_some(Self(key))
    }

    fn keys(&self) -> Vec<String> {
        let mut name = [0u16; 256];
        (0..)
            .map_while(|i| {
                let mut len = name.len() as u32;
                // SAFETY: `name` dài hơn giới hạn 255 ký tự của tên khoá, `len` luôn đặt lại đúng sức chứa.
                let r = unsafe { RegEnumKeyExW(self.0, i, Some(PWSTR(name.as_mut_ptr())), &mut len, None, None, None, None) };
                (r == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&name[..len as usize]))
            })
            .collect()
    }

    fn text(&self, sub: &str, name: &str) -> Option<String> {
        let mut buf = [0u16; 512];
        let mut size = size_of_val(&buf) as u32;
        // SAFETY: `buf` có đúng `size` byte. RegGetValueW luôn kết thúc chuỗi bằng NUL.
        let r = unsafe {
            RegGetValueW(self.0, &HSTRING::from(sub), &HSTRING::from(name), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut size))
        };
        (r == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&buf[..size as usize / 2]).trim_end_matches('\0').to_owned())
    }
}

impl Drop for RegKey {
    fn drop(&mut self) {
        // SAFETY: Khoá do `open` mở và chỉ đóng một lần.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

/// Mọi cổng COM Windows đang có, gồm cả Bluetooth.
fn serial_ports() -> Vec<String> {
    let mut out = Vec::new();
    let mut key = HKEY::default();
    // SAFETY: Bộ đệm nằm trên ngăn xếp, kích thước đặt lại trước mỗi lời gọi, khoá đóng sau khi đọc.
    unsafe {
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, w!(r"HARDWARE\DEVICEMAP\SERIALCOMM"), None, KEY_READ, &mut key) != ERROR_SUCCESS {
            return out;
        }
        for i in 0.. {
            let (mut name, mut data) = ([0u16; 256], [0u16; 64]);
            let (mut n, mut d) = (name.len() as u32, size_of_val(&data) as u32);
            let r = RegEnumValueW(key, i, Some(PWSTR(name.as_mut_ptr())), &mut n, None, None, Some(data.as_mut_ptr().cast()), Some(&mut d));
            if r != ERROR_SUCCESS {
                break;
            }
            out.push(String::from_utf16_lossy(&data[..d as usize / 2]).trim_end_matches('\0').to_owned());
        }
        let _ = RegCloseKey(key);
    }
    out.sort();
    out
}

/// Các cổng COM đi qua USB, kèm tên chip. Registry nhớ cả thiết bị từng cắm nên phải hỏi lại Windows cái nào đang có.
fn usb_boards(coms: &[String]) -> Vec<Board> {
    let mut out: Vec<Board> = Vec::new();
    for bus in ["USB", "FTDIBUS"] {
        let Some(root) = RegKey::open(HKEY_LOCAL_MACHINE, &format!(r"SYSTEM\CurrentControlSet\Enum\{bus}")) else { continue };
        for device in root.keys() {
            let Some((vid, pid)) = ids(&device) else { continue };
            let Some(key) = RegKey::open(root.0, &device) else { continue };
            for instance in key.keys() {
                let Some(com) = key.text(&format!(r"{instance}\Device Parameters"), "PortName").filter(|c| coms.contains(c)) else { continue };
                if out.iter().any(|b| b.com == com) || !present(&format!(r"{bus}\{device}\{instance}")) {
                    continue;
                }
                let label = || {
                    let s = key.text(&instance, "FriendlyName")?;
                    Some(s.split(" (COM").next()?.to_owned())
                };
                let name = chip(vid, pid).map(str::to_owned).or_else(label).unwrap_or_else(|| "USB Serial".into());
                out.push(Board { com, name, user: String::new() });
            }
        }
    }
    out
}

fn present(id: &str) -> bool {
    let mut node = 0;
    // SAFETY: Mã thiết bị là chuỗi kết thúc bằng NUL và còn sống suốt lời gọi.
    unsafe { CM_Locate_DevNodeW(&mut node, &HSTRING::from(id), CM_LOCATE_DEVNODE_NORMAL) == CR_SUCCESS }
}

/// `VID_1A86&PID_55D3` hoặc `VID_0403+PID_6001+…`
fn ids(device: &str) -> Option<(u16, u16)> {
    let hex = |tag: &str| u16::from_str_radix(device.split_once(tag)?.1.get(..4)?, 16).ok();
    Some((hex("VID_")?, hex("PID_")?))
}

fn chip(vid: u16, pid: u16) -> Option<&'static str> {
    Some(match (vid, pid) {
        (0x303A, 0x1001) => "ESP32 (USB JTAG)",
        (0x303A, _) => "ESP32 (USB)",
        (0x1A86, 0x7523 | 0x7522) => "CH340",
        (0x1A86, 0x55D3) => "CH343",
        (0x1A86, 0x55D4) => "CH9102",
        (0x1A86, 0x55D2) => "CH342",
        (0x10C4, 0xEA60) => "CP2102",
        (0x10C4, 0xEA70) => "CP2105",
        (0x0403, 0x6001) => "FT232",
        (0x0403, 0x6010) => "FT2232",
        (0x0403, 0x6014) => "FT232H",
        (0x0403, 0x6015) => "FT231X",
        (0x067B, _) => "PL2303",
        (0x0483, 0x5740) => "STM32 (USB)",
        (0x0483, 0x374A..=0x3757) => "ST-Link",
        (0x2E8A, _) => "Raspberry Pi Pico",
        (0x2341 | 0x2A03, _) => "Arduino",
        (0x239A, _) => "Adafruit",
        (0x1366, _) => "J-Link",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mở thật một cửa sổ với cổng không tồn tại. Chạy tay: `cargo test -p pilune-platform live_serial -- --ignored`.
    #[test]
    #[ignore = "mở một cửa sổ lệnh thật"]
    fn live_serial() {
        assert!(open_serial("COM250"));
    }

    #[test]
    fn serial_command_takes_only_a_real_port_name() {
        assert_eq!(serial_line("COM17", r"C:\Users\a b\pio.exe").unwrap(),
            r#"/k "chcp 65001>nul & title Serial COM17 & "C:\Users\a b\pio.exe" device monitor -p COM17 -b 115200""#);
        for bad in ["", "COM", "COM1 & del", "COM1234", "com1", "LPT1"] {
            assert_eq!(serial_line(bad, "pio.exe"), None, "{bad}");
        }
    }

    fn call(exe: &str, cmd: &str) -> Option<Call> {
        parse(exe, &split(cmd), r"D:\Work\Door_M5")
    }
    fn work(exe: &str, cmd: &str) -> Option<String> {
        call(exe, cmd).and_then(|c| c.work)
    }

    #[test]
    fn commands_from_real_tools() {
        let c = call("python", r#""C:\Users\a b\python.exe" -m platformio run -d waveshare_4b -e waveshare-4b -t upload --upload-port COM17"#).unwrap();
        assert_eq!((c.name, c.work.as_deref(), c.com.as_deref()), ("PlatformIO", Some("Nạp waveshare-4b"), Some("COM17")));
        let a = agent(7, 100, &c);
        assert_eq!((a.title.as_str(), a.step.as_str()), ("Nạp waveshare-4b · waveshare_4b", "Nạp waveshare-4b · COM17"));

        let c = call("python", r"python.exe C:/p/tool-esptoolpy/esptool.py --chip esp32s3 -p COM17 -b 921600 write_flash -z 0x20000 fw.bin").unwrap();
        assert_eq!((c.name, c.work.as_deref(), c.com.as_deref()), ("esptool", Some("Nạp esp32s3"), Some("COM17")));

        assert_eq!(work("pio", "pio run").as_deref(), Some("Build"));
        // Màn hình serial giữ cổng nhưng không phải việc có lúc xong.
        let c = call("pio", "pio device monitor --port=com5").unwrap();
        assert_eq!((c.work, c.com.as_deref()), (None, Some("COM5")));
        assert_eq!(work("pio", "pio run -t upload -t monitor -p COM5"), None);
        assert_eq!(work("idf.py", "idf.py -p COM3 flash").as_deref(), Some("Nạp"));
        assert_eq!(work("cargo", "cargo +nightly build --release").as_deref(), Some("Build release"));
        assert_eq!(work("arduino-cli", "arduino-cli compile -b esp32:esp32:esp32 -u -p COM4").as_deref(), Some("Nạp"));

        for (exe, cmd) in [
            ("cargo", "cargo check --workspace --message-format=json"),
            ("cargo", "cargo build --message-format=json"),
            ("cargo", "cargo run"),
            ("python", "python.exe -m platformio -c vscode home --port 45132"),
            ("python", "python.exe -m kv_cache_hud.mcp_server --data-dir C:/x"),
            ("python", "python.exe"),
            ("pio", "pio device list"),
            ("cmake", "cmake -S . -B build"),
        ] {
            assert_eq!(call(exe, cmd), None, "{cmd}");
        }
    }

    #[test]
    fn exit_code_decides_the_result() {
        let a = agent(7, 100, &call("pio", "pio run -e s3").unwrap());
        assert!(finished(a.clone(), 0, 103).is_none(), "lệnh quá ngắn");
        assert!(finished(a.clone(), CTRL_C, 200).is_none(), "người dùng tự dừng");
        let ok = finished(a.clone(), 0, 172).unwrap();
        assert_eq!((ok.state, ok.title.as_str(), ok.since), (AgentState::Done, "Build s3 · Door_M5 · 1 phút 12 giây", 172));
        assert_eq!(finished(a, 1, 130).unwrap().state, AgentState::Failed);
    }

    #[test]
    fn a_resetting_board_is_not_unplugged() {
        let b = |com: &str| Board { com: com.into(), name: "CH343".into(), user: String::new() };
        let mut list = Vec::new();
        settle(&mut list, vec![b("COM17"), b("COM3")]);
        assert_eq!(list[0].0.com, "COM3");
        settle(&mut list, vec![b("COM3")]);
        settle(&mut list, vec![b("COM3"), b("COM17")]);
        assert!(list.len() == 2 && list.iter().all(|x| x.1 == 0));
        for _ in 0..GONE_POLLS {
            settle(&mut list, vec![b("COM3")]);
        }
        assert_eq!(list.len(), 1);
        assert_eq!(ids("VID_0403+PID_6001+A50285BIA"), Some((0x0403, 0x6001)));
        assert_eq!(ids("ROOT_HUB30"), None);
    }

    #[test]
    fn finds_this_process_tree() {
        let procs = processes();
        let me = std::process::id();
        assert!(procs.contains_key(&me) && ancestors(me, &procs).all(|p| p != me));
    }

    /// Chạy tay trên máy thật: `cargo test -p pilune-platform bench -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_bench() {
        let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        let mut bench = Bench::default();
        for _ in 0..3 {
            let at = std::time::Instant::now();
            let (jobs, boards) = bench.read(now());
            println!("{:?} {boards:?}", at.elapsed());
            for j in jobs {
                println!("  {:?} {} | {} | {} | {}s", j.state, j.name, j.title, j.step, now() - j.since);
            }
        }
        println!("{:?}", serial_ports());
    }
}
