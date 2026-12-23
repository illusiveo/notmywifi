//! Draws the live screen as lines of text with colour codes.

use crate::judge::{self, Blame, Outcome, Reading, HOPS, SERVER, SPIKE_MS};
use crate::session::{show_ms, Session, HOP_NAMES};

const RESET: &str = "\x1b[0m";
const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[90m";
const RED: &str = "\x1b[91m";
const GREEN: &str = "\x1b[92m";
const YELLOW: &str = "\x1b[93m";

/// The verdict on screen covers the last minute.
const WINDOW: usize = 60;
const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

pub fn frame(session: &Session, width: usize, height: usize, message: &str) -> Vec<String> {
    let path = &session.path;
    let recent = session.blames.len().saturating_sub(WINDOW);
    let verdict = judge::verdict(&session.blames[recent..]);
    let secs = session.ticks.len();
    let mut lines = Vec::new();

    let demo = if path.demo {
        format!("  {YELLOW}DEMO, SIMULATED{RESET}")
    } else {
        String::new()
    };
    lines.push(String::new());
    lines.push(format!(
        "  {BOLD}notmywifi{RESET}  {DIM}{:02}:{:02}:{:02}  {}  {}{RESET}{demo}",
        secs / 3600,
        secs / 60 % 60,
        secs % 60,
        path.link_name(),
        path.adapter
    ));
    lines.push(String::new());
    lines.push(route_line(session, verdict.outcome));
    lines.push(String::new());

    let base = judge::baselines(&session.ticks);
    let spark_width = width.saturating_sub(58).clamp(8, WINDOW);
    lines.push(format!(
        "  {DIM}{:<10}{:<17}{:>8}{:>9}{:>8}{RESET}",
        "", "", "now", "typical", "lost"
    ));
    for hop in 0..HOPS {
        let Some(address) = path.address(hop) else {
            if hop != SERVER {
                lines.push(format!(
                    "  {:<10}{DIM}doesn't answer pings{RESET}",
                    HOP_NAMES[hop]
                ));
            }
            continue;
        };
        let stats = judge::stats(&session.ticks[recent..], hop);
        let now = match session.ticks.last().map(|t| t[hop]) {
            Some(Reading::Ms(ms)) => show_ms(Some(ms)),
            Some(Reading::Lost) => "lost".into(),
            _ => "-".into(),
        };
        let from = session.ticks.len().saturating_sub(spark_width);
        let spark: String = session.ticks[from..]
            .iter()
            .map(|t| bar(t[hop], base[hop]))
            .collect();
        lines.push(format!(
            "  {:<10}{DIM}{:<17}{RESET}{now:>8}{:>9}{:>7.0}%  {spark}{RESET}",
            HOP_NAMES[hop],
            shorten(&address, 16),
            show_ms(stats.typical),
            stats.loss_percent
        ));
    }
    lines.push(String::new());

    let color = match verdict.outcome {
        Outcome::TooEarly => DIM,
        Outcome::Fine => GREEN,
        Outcome::Mixed => YELLOW,
        Outcome::Culprit(_) => RED,
    };
    let side = format!("  {color}┃{RESET} ");
    lines.push(format!(
        "{side}{color}{BOLD}{}{RESET}",
        verdict.title(path.link)
    ));
    for line in verdict.advice() {
        lines.push(format!("{side}{line}"));
    }
    lines.push(format!(
        "{side}{DIM}{} of the last {} checks had lag{RESET}",
        verdict.bad, verdict.total
    ));
    lines.push(String::new());

    let room = height.saturating_sub(lines.len() + 4).min(8);
    if !session.events.is_empty() && room > 0 {
        lines.push(format!("  {DIM}Lag log{RESET}"));
        for event in session.events.iter().rev().take(room) {
            lines.push(format!(
                "  {DIM}{}{RESET}  {:<16} {DIM}{}{RESET}",
                event.clock,
                judge::blame_name(event.blame, path.link),
                event.describe()
            ));
        }
        lines.push(String::new());
    }
    lines.push(if message.is_empty() {
        format!("  {DIM}s{RESET} save report  {DIM}r{RESET} restart  {DIM}q{RESET} quit")
    } else {
        format!("  {GREEN}{message}{RESET}")
    });

    lines.truncate(height.saturating_sub(1).max(1));
    lines.iter().map(|line| clip(line, width)).collect()
}

/// You ━━━ Router ━━━ ISP ━╳━ Internet
fn route_line(session: &Session, outcome: Outcome) -> String {
    let path = &session.path;
    let mut line = format!("  {BOLD}You{RESET}");
    for (hop, name) in HOP_NAMES.iter().enumerate() {
        if path.address(hop).is_none() {
            continue;
        }
        let broken = match outcome {
            Outcome::Culprit(Blame::Home) => hop == judge::ROUTER,
            Outcome::Culprit(Blame::Isp) => hop == judge::ISP,
            Outcome::Culprit(Blame::PastRouter | Blame::Upstream | Blame::Unknown) => {
                hop == judge::NET
            }
            Outcome::Culprit(Blame::Server) => hop == SERVER,
            _ => false,
        };
        let link = match outcome {
            Outcome::TooEarly => format!("{DIM}━━━━━{RESET}"),
            _ if broken => format!("{RED}━━╳━━{RESET}"),
            _ => format!("{GREEN}━━━━━{RESET}"),
        };
        line += &format!(" {link} {BOLD}{name}{RESET}");
    }
    line
}

fn bar(reading: Reading, base: f32) -> String {
    match reading {
        Reading::Absent => " ".into(),
        Reading::Lost => format!("{RED}×"),
        Reading::Ms(ms) => {
            let over = (ms - base).max(0.0);
            let level = ((over / 200.0 * 7.0).round() as usize).min(7);
            let color = if over >= SPIKE_MS * 2.0 {
                RED
            } else if over >= SPIKE_MS {
                YELLOW
            } else {
                GREEN
            };
            format!("{color}{}", BARS[level])
        }
    }
}

fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    text.chars().take(max - 1).chain(['…']).collect()
}

/// Cuts a line to `width` visible characters, leaving colour codes intact.
fn clip(line: &str, width: usize) -> String {
    let mut out = String::with_capacity(line.len());
    let mut seen = 0;
    let mut in_code = false;
    for c in line.chars() {
        if in_code {
            in_code = !c.is_ascii_alphabetic();
        } else if c == '\x1b' {
            in_code = true;
        } else {
            seen += 1;
            if seen > width {
                continue;
            }
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::{path, Demo};

    fn plain(line: &str) -> String {
        let mut in_code = false;
        line.chars()
            .filter(|c| {
                if *c == '\x1b' {
                    in_code = true;
                }
                let keep = !in_code;
                if in_code && c.is_ascii_alphabetic() {
                    in_code = false;
                }
                keep
            })
            .collect()
    }

    #[test]
    fn frames_fit_any_window() {
        let mut demo = Demo::new("isp");
        let mut session = Session::new(path("isp").unwrap());
        for count in 0..150 {
            for (width, height) in [(1, 1), (20, 5), (80, 24), (200, 60)] {
                let lines = frame(&session, width, height, "");
                assert!(lines.len() <= height, "{count} {width}x{height}");
                assert!(lines.iter().all(|l| plain(l).chars().count() <= width));
            }
            session.push(demo.next(), "12:00:00".into());
        }
    }

    #[test]
    fn clip_keeps_colour_codes() {
        assert_eq!(clip("\x1b[91mhello\x1b[0m", 2), "\x1b[91mhe\x1b[0m");
    }

    #[test]
    fn long_names_are_shortened() {
        assert_eq!(shorten("abcdefgh", 5), "abcd…");
        assert_eq!(shorten("abc", 5), "abc");
    }
}
