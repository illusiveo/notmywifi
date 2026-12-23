#[cfg(not(windows))]
compile_error!("notmywifi only runs on Windows.");

mod demo;
mod judge;
mod session;
mod ui;
mod win;

use std::io::{self, Write};
use std::net::{Ipv4Addr, SocketAddr, ToSocketAddrs};
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use demo::Demo;
use judge::Tick;
use session::{clock, Path, Session};

const HELP: &str = "\
notmywifi - is the lag your Wi-Fi, your ISP or the server?

Usage: notmywifi [options]

  --server <host>    also measure a server, for example a game server
  --once [seconds]   check for a while (default 30), print a report and exit
  --demo <kind>      simulated lag to look at: wifi, isp or server
  -h, --help         show this help
  -V, --version      show the version

Keys: s saves a report, r restarts, q quits.";

#[derive(Default, Debug, PartialEq)]
struct Args {
    server: Option<String>,
    once: Option<u32>,
    demo: Option<String>,
    /// Hidden: print one demo frame and exit. Used to make the README image.
    frame: bool,
    help: bool,
    version: bool,
}

fn parse(args: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut parsed = Args::default();
    let mut args = args.peekable();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--server" => {
                parsed.server = Some(args.next().ok_or("--server needs a host name or address")?);
            }
            "--once" => {
                let seconds = match args.next_if(|a| !a.starts_with('-')) {
                    None => 30,
                    Some(text) => text
                        .parse()
                        .ok()
                        .filter(|s| (5..=86_400).contains(s))
                        .ok_or("--once needs a number of seconds from 5 to 86400")?,
                };
                parsed.once = Some(seconds);
            }
            "--demo" => {
                let kind = args.next().unwrap_or_default();
                if demo::path(&kind).is_none() {
                    return Err("--demo needs wifi, isp or server".into());
                }
                parsed.demo = Some(kind);
            }
            "--frame" => parsed.frame = true,
            "-h" | "--help" => parsed.help = true,
            "-V" | "--version" => parsed.version = true,
            other => return Err(format!("unknown option {other} (try --help)")),
        }
    }
    if parsed.frame && parsed.demo.is_none() {
        return Err("--frame only works with --demo".into());
    }
    if parsed.server.is_some() && parsed.demo.is_some() {
        return Err("--server and --demo can't be combined".into());
    }
    Ok(parsed)
}

fn resolve(host: &str) -> Result<Ipv4Addr, String> {
    (host, 0)
        .to_socket_addrs()
        .map_err(|_| format!("can't find a server called {host}"))?
        .find_map(|addr| match addr {
            SocketAddr::V4(v4) => Some(*v4.ip()),
            SocketAddr::V6(_) => None,
        })
        .ok_or_else(|| format!("{host} has no IPv4 address"))
}

fn find_path(args: &Args) -> Result<Path, String> {
    if let Some(kind) = &args.demo {
        return demo::path(kind).ok_or_else(|| "unknown demo".into());
    }
    let server = match &args.server {
        None => None,
        Some(host) => Some((host.clone(), resolve(host)?)),
    };
    Path::discover(server)
}

/// Measures once a second on its own thread, until the receiver is dropped.
fn start_sampling(path: Path, demo: Option<Demo>) -> Receiver<Tick> {
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        let mut demo = demo;
        loop {
            let start = Instant::now();
            let tick = match &mut demo {
                Some(demo) => demo.next(),
                None => path.measure(),
            };
            if send.send(tick).is_err() {
                return;
            }
            thread::sleep(Duration::from_secs(1).saturating_sub(start.elapsed()));
        }
    });
    receive
}

/// Demos start with a minute of history, so there is something to see at once.
fn begin(args: &Args, path: Path) -> (Session, Receiver<Tick>) {
    let mut session = Session::new(path.clone());
    let mut demo = args.demo.as_deref().map(Demo::new);
    if let Some(demo) = &mut demo {
        for i in 0..75 {
            session.push(demo.next(), format!("21:{:02}:{:02}", 14 + i / 60, i % 60));
        }
    }
    (session, start_sampling(path, demo))
}

fn run_once(args: &Args, path: Path, seconds: u32) -> Session {
    let mut session = Session::new(path.clone());
    let ticks = start_sampling(path, args.demo.as_deref().map(Demo::new));
    while session.ticks.len() < seconds as usize && !win::stop_requested() {
        match ticks.recv_timeout(Duration::from_millis(100)) {
            Ok(tick) => session.push(tick, clock()),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    session
}

fn save_report(session: &Session) -> String {
    let (y, mo, d, h, mi, s) = win::local_time();
    let name = format!("notmywifi-{y}{mo:02}{d:02}-{h:02}{mi:02}{s:02}.txt");
    let text = session.report().replace('\n', "\r\n");
    match std::fs::write(&name, text) {
        Ok(()) => {
            let folder = std::env::current_dir().unwrap_or_default();
            format!("Saved {}", folder.join(name).display())
        }
        Err(error) => format!("Couldn't save the report: {error}"),
    }
}

/// Uses the alternate screen, and always gives the normal one back.
struct Screen;

impl Screen {
    fn open() -> Self {
        print!("\x1b[?1049h\x1b[?25l\x1b[2J");
        Screen
    }

    fn draw(&self, lines: &[String]) -> io::Result<()> {
        let mut out = String::from("\x1b[H");
        out += &lines.join("\x1b[K\r\n");
        out += "\x1b[K\x1b[J";
        let mut stdout = io::stdout().lock();
        stdout.write_all(out.as_bytes())?;
        stdout.flush()
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        print!("\x1b[?25h\x1b[?1049l");
        let _ = io::stdout().flush();
    }
}

fn run_live(args: &Args, path: Path) -> Result<Session, String> {
    let (mut session, mut ticks) = begin(args, path);
    let screen = Screen::open();
    let mut message = (String::new(), Instant::now());
    let mut size = (0, 0);
    let mut dirty = true;
    while !win::stop_requested() {
        match ticks.try_recv() {
            Ok(tick) => {
                session.push(tick, clock());
                dirty = true;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => return Err("measuring stopped".into()),
        }
        match win::read_key().map(|c| c.to_ascii_lowercase()) {
            Some('q' | '\x1b' | '\x03') => break,
            Some('s') => {
                message = (save_report(&session), Instant::now());
                dirty = true;
            }
            Some('r') => {
                (session, ticks) = begin(args, find_path(args)?);
                dirty = true;
            }
            _ => {}
        }
        if !message.0.is_empty() && message.1.elapsed() > Duration::from_secs(5) {
            message.0.clear();
            dirty = true;
        }
        let now = win::console_size();
        if dirty || now != size {
            size = now;
            dirty = false;
            let lines = ui::frame(&session, size.0, size.1, &message.0);
            screen.draw(&lines).map_err(|e| e.to_string())?;
        }
        thread::sleep(Duration::from_millis(40));
    }
    Ok(session)
}

fn run() -> Result<(), String> {
    let args = parse(std::env::args().skip(1))?;
    if args.help {
        println!("{HELP}");
        return Ok(());
    }
    if args.version {
        println!("notmywifi {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let console = win::setup_console();
    win::catch_ctrl_c();
    if console && !args.frame && args.demo.is_none() {
        println!("Finding your router and ISP...");
    }
    let path = find_path(&args)?;
    if args.frame {
        let (session, _) = begin(&args, path);
        println!("{}", ui::frame(&session, 100, 32, "").join("\n"));
        return Ok(());
    }
    // Without a console to draw on, fall back to a single check.
    let seconds = args.once.or((!console).then_some(30));
    let session = match seconds {
        Some(seconds) => {
            if console {
                println!("Checking for {seconds} seconds. Ctrl+C stops early.\n");
            }
            run_once(&args, path, seconds)
        }
        None => run_live(&args, path)?,
    };
    println!("{}", session.report());
    Ok(())
}

fn main() -> ExitCode {
    let code = match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("notmywifi: {error}");
            ExitCode::FAILURE
        }
    };
    if win::owns_console() {
        println!("Press Enter to close.");
        let _ = io::stdin().read_line(&mut String::new());
    }
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(text: &str) -> Result<Args, String> {
        parse(text.split_whitespace().map(String::from))
    }

    #[test]
    fn reads_options() {
        assert_eq!(args("").unwrap(), Args::default());
        assert_eq!(args("--once").unwrap().once, Some(30));
        let both = args("--once 60 --server example.com").unwrap();
        assert_eq!(both.once, Some(60));
        assert_eq!(both.server.as_deref(), Some("example.com"));
        assert_eq!(args("--once --demo isp").unwrap().once, Some(30));
    }

    #[test]
    fn rejects_bad_options() {
        for bad in [
            "--once 2",
            "--once soon",
            "--server",
            "--demo",
            "--demo cat",
            "--frame",
            "--demo isp --server a.b",
            "hello",
        ] {
            assert!(args(bad).is_err(), "{bad}");
        }
    }
}
