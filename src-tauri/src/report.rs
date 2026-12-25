//! The report a user can paste into a public bug report: what this computer is, what it can
//! capture and encode with, and the newest problems. Nothing here is ever sent by itself.
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::net::{IpAddr, SocketAddr};
use std::sync::Mutex;

use tracing_subscriber::layer::{Context, Layer};

const KEPT: usize = 20;
const MAX_REPORT: usize = 256 * 1024;

static PROBLEMS: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
static CAPTURE: Mutex<&str> = Mutex::new("");

/// Keeps the newest problems, scrubbed before they are stored.
pub fn note_problem(text: &str) {
    let text = scrub(text.trim());
    if text.is_empty() {
        return;
    }
    let mut end = text.len().min(300);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let line = format!("{}  {}", chrono::Local::now().format("%H:%M:%S"), text[..end].replace(['\n', '\r'], " "));
    let mut problems = PROBLEMS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    // The same problem many times a second would push out everything else.
    if problems.back().is_some_and(|last| last[10..] == line[10..]) {
        problems.pop_back();
    }
    if problems.len() == KEPT {
        problems.pop_front();
    }
    problems.push_back(line);
}

/// What the picture comes from while hosting, for example "DXGI".
pub fn set_capture(name: &'static str) {
    *CAPTURE.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = name;
}

/// Feeds the log's warnings and errors into [`note_problem`].
pub struct ProblemLog;

impl<S: tracing::Subscriber> Layer<S> for ProblemLog {
    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
        // Other crates warn about things that are normal here, such as a relay that is slow.
        if *event.metadata().level() > tracing::Level::WARN || !event.metadata().target().starts_with("vmax") {
            return;
        }
        #[derive(Default)]
        struct Text(String);
        impl tracing::field::Visit for Text {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                let _ = if field.name() == "message" {
                    write!(self.0, "{value:?} ")
                } else {
                    write!(self.0, "{}={value:?} ", field.name())
                };
            }
        }
        let mut text = Text::default();
        event.record(&mut text);
        note_problem(&format!("{} {}", event.metadata().level(), text.0));
    }
}

/// One Markdown block for a GitHub issue: the page's own report, this computer and the newest problems.
#[tauri::command]
pub async fn finish_report(report: String) -> Result<String, String> {
    if report.len() > MAX_REPORT {
        return Err("The report is too long.".into());
    }
    tokio::task::spawn_blocking(move || markdown(&report)).await.map_err(|error| error.to_string())
}

/// A message the page showed, so it is in a report made later.
#[tauri::command]
pub fn note_page_problem(text: String) {
    note_problem(&text);
}

fn markdown(report: &str) -> String {
    let mut text = report.trim().to_owned();
    if !text.is_empty() {
        text.push_str("\n\n");
    }
    text.push_str("[computer]\n");
    for (name, value) in computer() {
        let _ = writeln!(text, "  {name:<10} {}", if value.is_empty() { "—" } else { &value });
    }
    text.push_str("\n[problems]\n");
    let problems = PROBLEMS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if problems.is_empty() {
        text.push_str("  none\n");
    }
    for problem in problems.iter() {
        let _ = writeln!(text, "  {problem}");
    }
    // A fence inside would end the block early.
    format!("```text\n{}```\n", scrub(&text).replace("```", "'''"))
}

/// Name and value lines about this computer.
pub(crate) fn computer() -> Vec<(&'static str, String)> {
    let capture = *CAPTURE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    #[allow(unused_mut)]
    let mut lines = vec![
        ("desklasso", env!("CARGO_PKG_VERSION").to_owned()),
        ("system", system()),
        ("cpu", std::env::consts::ARCH.to_owned()),
    ];
    #[cfg(target_os = "windows")]
    {
        let mut gpus: Vec<String> = Vec::new();
        for gpu in crate::capture::win::list_gpus() {
            // A virtual screen can list its card a second time.
            if !gpus.contains(&gpu.name) {
                gpus.push(gpu.name);
            }
        }
        lines.push(("gpu", gpus.join(", ")));
        lines.push(("encoders", crate::encoder::win::hardware_encoders().join(", ")));
        lines.push(("capture", if capture.is_empty() { "DXGI (not hosting now)".into() } else { capture.into() }));
    }
    #[cfg(target_os = "linux")]
    lines.extend(crate::commands::linux_report_lines(capture));
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    lines.push(("capture", capture.into()));
    lines
}

#[cfg(target_os = "windows")]
fn system() -> String {
    use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    use windows_core::{HSTRING, w};
    let read = |name: &str| {
        let mut buffer = [0u16; 64];
        let mut size = size_of_val(&buffer) as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion"),
                &HSTRING::from(name),
                RRF_RT_REG_SZ,
                None,
                Some(buffer.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        let end = buffer.iter().position(|unit| *unit == 0).unwrap_or(0);
        if status.is_ok() { String::from_utf16_lossy(&buffer[..end]) } else { String::new() }
    };
    let build = read("CurrentBuild");
    // Windows 11 still calls itself Windows 10 in the registry.
    let name = if build.parse::<u32>().is_ok_and(|build| build >= 22_000) { "Windows 11" } else { "Windows 10" };
    format!("{name} {} (build {build})", read("DisplayVersion"))
}

#[cfg(target_os = "linux")]
fn system() -> String {
    std::fs::read_to_string("/etc/os-release").ok().and_then(|text| pretty_name(&text)).unwrap_or_else(|| "Linux".into())
}

#[cfg(any(target_os = "linux", test))]
fn pretty_name(os_release: &str) -> Option<String> {
    let value = os_release.lines().find_map(|line| line.strip_prefix("PRETTY_NAME="))?;
    Some(value.trim().trim_matches(['"', '\'']).to_owned())
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn system() -> String {
    std::env::consts::OS.into()
}

/// Takes out everything that points at a person: addresses, invites, keys, names and folders.
pub fn scrub(text: &str) -> String {
    let own = [
        (std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_default(), "~"),
        (std::env::var("COMPUTERNAME").ok().or_else(host_name).unwrap_or_default(), "<computer>"),
        (std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_default(), "<user>"),
    ];
    scrub_with(text, &own)
}

fn host_name() -> Option<String> {
    Some(std::fs::read_to_string("/etc/hostname").ok()?.trim().to_owned())
}

fn scrub_with(text: &str, own: &[(String, &str)]) -> String {
    let mut text = text.to_owned();
    for (index, (word, label)) in own.iter().enumerate() {
        // "pc" or "me" would also hit ordinary words; "/" is the home folder of system accounts.
        if word.len() >= if index == 0 { 4 } else { 3 } {
            text = replace_word(&text, word, label);
        }
    }
    text.split_inclusive('\n').map(scrub_line).collect()
}

/// Replaces `word` in any letter case, where it is not part of a longer word.
fn replace_word(text: &str, word: &str, label: &str) -> String {
    let (lower, word) = (text.to_ascii_lowercase(), word.to_ascii_lowercase());
    let part = |c: char| c.is_alphanumeric();
    let (mut out, mut from) = (String::with_capacity(text.len()), 0);
    while let Some(at) = lower[from..].find(&word).map(|at| at + from) {
        let end = at + word.len();
        let whole = !lower[..at].chars().next_back().is_some_and(part) && !lower[end..].chars().next().is_some_and(part);
        out.push_str(&text[from..at]);
        out.push_str(if whole { label } else { &text[at..end] });
        from = end;
    }
    out + &text[from..]
}

/// The names of values that let someone in.
const SECRETS: [&str; 11] =
    ["key", "k", "token", "ticket", "secret", "password", "credential", "sig", "fp", "pin", "mac"];

fn scrub_line(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while !rest.is_empty() {
        // A link goes as a whole, up to a space or a quote.
        if let Some(label) = link_label(rest) {
            let end = rest.find(|c: char| c.is_whitespace() || "\"'<>`)".contains(c)).unwrap_or(rest.len());
            out.push_str(label);
            rest = &rest[end..];
            continue;
        }
        let word = |c: char| c.is_alphanumeric() || ".:-_@%+".contains(c);
        let end = rest.find(|c: char| !word(c)).unwrap_or(rest.len());
        if end == 0 {
            let next = rest.chars().next().map_or(1, char::len_utf8);
            out.push_str(&rest[..next]);
            rest = &rest[next..];
            continue;
        }
        let (token, after) = rest.split_at(end);
        out.push_str(&scrub_token(token, &out));
        rest = after;
    }
    out
}

fn link_label(text: &str) -> Option<&'static str> {
    let starts = |prefix: &str| text.get(..prefix.len()).is_some_and(|start| start.eq_ignore_ascii_case(prefix));
    if starts("vmax://") || starts("desklasso://") || starts("https://vibexme.github.io/Desklasso/join") {
        return Some("<invite>");
    }
    ["ws://", "wss://", "http://", "https://", "turn:", "turns:", "stun:"].into_iter().any(starts).then_some("<address>")
}

fn scrub_token(token: &str, before: &str) -> String {
    let bare = token.trim_end_matches([':', '.', '-']);
    let tail = &token[bare.len()..];
    if bare.is_empty() {
        return token.into();
    }
    // name=value and "name": "value"
    let name = before.trim_end_matches(['"', '\'', ' ']);
    if let Some(name) = name.strip_suffix(['=', ':']) {
        let name = name.trim_end_matches(['"', '\'']).rsplit(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or("");
        if SECRETS.iter().any(|secret| name.eq_ignore_ascii_case(secret)) {
            return format!("<hidden>{tail}");
        }
    }
    // C:\Users\name and /home/name, also of someone else.
    let folder = before.to_ascii_lowercase();
    if ["\\users\\", "/users/", "/home/", "\\\\"].iter().any(|parent| folder.ends_with(parent)) {
        return format!("<user>{tail}");
    }
    if bare.contains('@') && bare.contains('.') {
        return format!("<email>{tail}");
    }
    // A browser writes its version like an address: Chrome/131.0.0.0.
    let version = bare.ends_with(".0.0.0") && before.ends_with('/');
    if !version && is_address(bare) {
        return format!("<ip>{tail}");
    }
    let hex = |part: &str| part.len() == 2 && part.bytes().all(|b| b.is_ascii_hexdigit());
    if [':', '-'].iter().any(|sign| bare.split(*sign).count() == 6 && bare.split(*sign).all(hex)) {
        return format!("<mac>{tail}");
    }
    let code = |part: &str| part.len() == 4 && part.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
    if bare.len() == 9 && bare.split('-').count() == 2 && bare.split('-').all(code) {
        return format!("<code>{tail}");
    }
    // Keys, tickets and fingerprints are long and have no words in them.
    if bare.len() >= 24 && bare.bytes().filter(u8::is_ascii_digit).count() >= 3 && !bare.contains('.') {
        return format!("<hidden>{tail}");
    }
    token.into()
}

fn is_address(text: &str) -> bool {
    let plain = text.split('%').next().unwrap_or(text);
    // "::" alone is part of a Rust path, not an address.
    plain.len() > 3 && (plain.parse::<IpAddr>().is_ok() || text.parse::<SocketAddr>().is_ok())
}

/// `--self-test` on Windows: the same facts as the report, on the command line.
#[cfg(target_os = "windows")]
pub fn windows_self_test() -> i32 {
    let mut healthy = false;
    for (name, value) in computer() {
        println!("{name:<10} {value}");
        healthy |= name == "encoders" && !value.is_empty();
    }
    if healthy {
        0
    } else {
        println!("No graphics card here can encode video. Hosting works, but uses the processor.");
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clean(text: &str) -> String {
        let own = [("C:\\Users\\anna".to_string(), "~"), ("ANNAS-PC".into(), "<computer>"), ("anna".into(), "<user>")];
        scrub_with(text, &own)
    }

    #[test]
    fn a_report_has_nothing_that_points_at_a_person() {
        for (text, wanted) in [
            ("peer 192.168.1.20:5000 left", "peer <ip> left"),
            ("via [fe80::1c2d:3e4f]:80 now", "via [<ip>]:80 now"),
            ("2001:db8::7, 10.0.0.4.", "<ip>, <ip>."),
            ("open vmax://join/auto?ticket=abc&key=def now", "open <invite> now"),
            ("open desklasso://join/auto?ticket=abc&key=def now", "open <invite> now"),
            ("(https://vibexme.github.io/Desklasso/join.html#auto?key=x)", "(<invite>)"),
            ("relay wss://my.relay.example/path failed", "relay <address> failed"),
            ("C:\\Users\\Anna\\Downloads\\a.txt", "~\\Downloads\\a.txt"),
            ("D:\\Users\\bob\\x and /home/carol/y", "D:\\Users\\<user>\\x and /home/<user>/y"),
            ("annas-pc says hi to Anna", "<computer> says hi to <user>"),
            ("{\"token\":\"s3cret\"} key=abc", "{\"token\":\"<hidden>\"} key=<hidden>"),
            ("code K7Q2-MX4R, mac 00:1a:2b:3c:4d:5e", "code <code>, mac <mac>"),
            ("endpointaaq4z8bk2m7f0c9d1e6h3", "<hidden>"),
            ("mail me@example.com", "mail <email>"),
        ] {
            assert_eq!(clean(text), wanted);
        }
    }

    #[test]
    fn useful_facts_stay_readable() {
        for text in [
            "Hardware H.265 1920x1080 4:2:0 Full Range (Opus Audio)",
            "Mozilla/5.0 (Windows NT 10.0) Chrome/131.0.0.0 Safari/537.36",
            "vmax_lib::net::hybrid failed at 12:30:45, rtt 23.40 ms",
            "Windows 11 25H2 (build 26300)",
            "NVIDIA GeForce RTX 3050, 0x887A0005",
            "Annabelle and channel",
        ] {
            assert_eq!(clean(text), text);
        }
    }

    #[test]
    fn the_newest_problems_are_kept_once_each() {
        for index in 0..30 {
            note_problem(&format!("problem {index} at 10.1.2.3"));
            note_problem(&format!("problem {index} at 10.1.2.3"));
        }
        let text = markdown("page report\n```");
        assert!(text.starts_with("```text\npage report\n'''") && text.ends_with("```\n"), "{text}");
        assert!(!text.contains("problem 9 ") && !text.contains("10.1.2.3"));
        assert_eq!(text.matches("problem 29 at <ip>").count(), 1, "{text}");
        assert!(text.contains("[computer]") && text.contains("system"));
    }

    #[test]
    fn linux_names_itself() {
        assert_eq!(pretty_name("ID=arch\nPRETTY_NAME=\"Arch Linux\"\n").as_deref(), Some("Arch Linux"));
        assert_eq!(pretty_name("ID=arch"), None);
    }
}
