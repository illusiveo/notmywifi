//! One monitoring run: which hops to measure, the readings and the lag log.

use std::fmt::Write;
use std::net::Ipv4Addr;
use std::thread;

use crate::judge::{self, Blame, Reading, Tick, HOPS, ISP, NET, ROUTER, SERVER};
use crate::win::{self, Link};

/// Two independent networks, so trouble at one of them is not called an outage.
pub const ANCHORS: [Ipv4Addr; 2] = [Ipv4Addr::new(1, 1, 1, 1), Ipv4Addr::new(8, 8, 8, 8)];
const TIMEOUT_MS: u32 = 1000;
const MAX_TTL: u8 = 128;

/// How to reach a hop: ping it directly, or let a ping expire there.
#[derive(Clone, Copy)]
pub struct Probe {
    pub shown: Ipv4Addr,
    target: Ipv4Addr,
    ttl: u8,
}

impl Probe {
    fn direct(addr: Ipv4Addr) -> Self {
        Probe {
            shown: addr,
            target: addr,
            ttl: MAX_TTL,
        }
    }

    fn at_ttl(shown: Ipv4Addr, ttl: u8) -> Self {
        Probe {
            shown,
            target: ANCHORS[0],
            ttl,
        }
    }

    /// Only for demos, which never send anything.
    pub fn simulated(shown: Ipv4Addr) -> Self {
        Probe::direct(shown)
    }

    fn measure(&self) -> Reading {
        match win::ping(self.target, self.ttl, TIMEOUT_MS) {
            Some(echo) if echo.arrived || self.ttl < MAX_TTL => Reading::Ms(echo.ms),
            _ => Reading::Lost,
        }
    }

    fn answers(&self) -> bool {
        (0..4).any(|_| self.measure() != Reading::Lost)
    }
}

#[derive(Clone)]
pub struct Path {
    pub link: Link,
    pub adapter: String,
    pub router: Option<Probe>,
    pub isp: Option<Probe>,
    pub server: Option<(String, Probe)>,
    pub demo: bool,
}

/// Home routers and modems use these. 10/8 is left out on purpose: many
/// providers use it inside their own network.
fn is_home_address(addr: Ipv4Addr) -> bool {
    let [a, b, ..] = addr.octets();
    (a == 192 && b == 168) || (a == 172 && (16..32).contains(&b))
}

impl Path {
    pub fn discover(server: Option<(String, Ipv4Addr)>) -> Result<Path, String> {
        let route = win::route_to(ANCHORS[0])
            .ok_or("Windows has no route to the internet. Is this PC connected?")?;

        // Ask each distance at once; waiting in turn could take many seconds.
        let hops: Vec<Option<Ipv4Addr>> = thread::scope(|scope| {
            let tries: Vec<_> = (1..=8u8)
                .map(|ttl| {
                    scope.spawn(move || {
                        (0..3)
                            .find_map(|_| win::ping(ANCHORS[0], ttl, TIMEOUT_MS))
                            .filter(|echo| !echo.arrived)
                            .map(|echo| echo.from)
                    })
                })
                .collect();
            tries.into_iter().map(|t| t.join().ok().flatten()).collect()
        });

        let router = route
            .gateway
            .map(Probe::direct)
            .filter(Probe::answers)
            .or_else(|| hops[0].map(|addr| Probe::at_ttl(addr, 1)));
        let isp = hops
            .iter()
            .enumerate()
            .skip(1)
            .find_map(|(i, hop)| {
                hop.filter(|addr| !is_home_address(*addr) && Some(*addr) != route.gateway)
                    .map(|addr| Probe::at_ttl(addr, i as u8 + 1))
            })
            .filter(Probe::answers);

        let server = match server {
            None => None,
            Some((name, addr)) => {
                let probe = Probe::direct(addr);
                if !probe.answers() {
                    return Err(format!(
                        "{name} ({addr}) doesn't answer pings, so it can't be measured.\n\
                         Many game servers block pings. Run without --server to check your own connection."
                    ));
                }
                Some((name, probe))
            }
        };

        Ok(Path {
            link: route.link,
            adapter: route.adapter,
            router,
            isp,
            server,
            demo: false,
        })
    }

    /// Pings every hop at the same moment.
    pub fn measure(&self) -> Tick {
        let probes: [Vec<Probe>; HOPS] = [
            self.router.into_iter().collect(),
            self.isp.into_iter().collect(),
            ANCHORS.into_iter().map(Probe::direct).collect(),
            self.server.iter().map(|(_, p)| *p).collect(),
        ];
        thread::scope(|scope| {
            let running = probes.map(|hop| {
                hop.into_iter()
                    .map(|probe| scope.spawn(move || probe.measure()))
                    .collect::<Vec<_>>()
            });
            running.map(|hop| {
                hop.into_iter()
                    .map(|t| t.join().unwrap_or(Reading::Lost))
                    .fold(Reading::Absent, better)
            })
        })
    }

    pub fn address(&self, hop: usize) -> Option<String> {
        match hop {
            ROUTER => self.router.map(|p| p.shown.to_string()),
            ISP => self.isp.map(|p| p.shown.to_string()),
            NET => Some("1.1.1.1/8.8.8.8".into()),
            _ => self.server.as_ref().map(|(name, _)| name.clone()),
        }
    }

    pub fn link_name(&self) -> &'static str {
        match self.link {
            Link::Wifi => "Wi-Fi",
            Link::Wired => "Cable",
            Link::Other => "VPN or other",
        }
    }
}

fn better(a: Reading, b: Reading) -> Reading {
    match (a, b) {
        (Reading::Ms(x), Reading::Ms(y)) => Reading::Ms(x.min(y)),
        (Reading::Ms(x), _) | (_, Reading::Ms(x)) => Reading::Ms(x),
        (Reading::Lost, _) | (_, Reading::Lost) => Reading::Lost,
        _ => Reading::Absent,
    }
}

/// A stretch of lag with a single cause.
pub struct Event {
    pub clock: String,
    pub blame: Blame,
    first: usize,
    last: usize,
    pub lost: usize,
    pub worst_ms: f32,
}

impl Event {
    pub fn describe(&self) -> String {
        let seconds = self.last - self.first + 1;
        let mut text = format!("{seconds}s");
        if self.worst_ms > 0.0 {
            let _ = write!(text, ", up to {:.0} ms", self.worst_ms);
        }
        if self.lost > 0 {
            let _ = write!(text, ", {} lost", self.lost);
        }
        text
    }
}

pub struct Session {
    pub path: Path,
    pub started: String,
    pub ticks: Vec<Tick>,
    pub blames: Vec<Blame>,
    pub events: Vec<Event>,
}

pub const HOP_NAMES: [&str; HOPS] = ["Router", "ISP", "Internet", "Server"];

impl Session {
    pub fn new(path: Path) -> Self {
        let (y, mo, d, h, mi, s) = win::local_time();
        Session {
            path,
            started: format!("{y}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}"),
            ticks: Vec::new(),
            blames: Vec::new(),
            events: Vec::new(),
        }
    }

    pub fn push(&mut self, tick: Tick, clock: String) {
        self.ticks.push(tick);
        let blame = judge::blame(&tick, &judge::baselines(&self.ticks));
        self.blames.push(blame);
        if blame == Blame::Clear {
            return;
        }
        let now = self.ticks.len() - 1;
        let hop = if blame == Blame::Server { SERVER } else { NET };
        // Join spikes that are at most two good checks apart.
        let continues = self
            .events
            .last()
            .is_some_and(|e| e.blame == blame && now - e.last <= 3);
        if !continues {
            self.events.push(Event {
                clock,
                blame,
                first: now,
                last: now,
                lost: 0,
                worst_ms: 0.0,
            });
        }
        if let Some(event) = self.events.last_mut() {
            event.last = now;
            match tick[hop] {
                Reading::Ms(ms) => event.worst_ms = event.worst_ms.max(ms),
                _ => event.lost += 1,
            }
        }
    }

    pub fn report(&self) -> String {
        let verdict = judge::verdict(&self.blames);
        let mut out = String::new();
        let demo = if self.path.demo {
            "  (DEMO, SIMULATED DATA)"
        } else {
            ""
        };
        let _ = writeln!(out, "notmywifi report{demo}");
        let _ = writeln!(out, "Started    {}", self.started);
        let _ = writeln!(out, "Checks     {} (one per second)", verdict.total);
        let _ = writeln!(
            out,
            "Connection {} - {}\n",
            self.path.link_name(),
            self.path.adapter
        );
        let _ = writeln!(out, "{}", verdict.title(self.path.link));
        for line in verdict.advice().iter().filter(|l| !l.is_empty()) {
            let _ = writeln!(out, "{line}");
        }
        let _ = writeln!(
            out,
            "{} of {} checks had lag.\n",
            verdict.bad, verdict.total
        );
        let _ = writeln!(
            out,
            "{:<10}{:<24}{:>9}{:>9}{:>8}",
            "", "", "typical", "worst", "lost"
        );
        for (hop, name) in HOP_NAMES.iter().enumerate() {
            let Some(address) = self.path.address(hop) else {
                if hop != SERVER {
                    let _ = writeln!(out, "{name:<10}doesn't answer pings");
                }
                continue;
            };
            let stats = judge::stats(&self.ticks, hop);
            let _ = writeln!(
                out,
                "{name:<10}{address:<24}{:>9}{:>9}{:>7.1}%",
                show_ms(stats.typical),
                show_ms(stats.worst),
                stats.loss_percent
            );
        }
        if !self.events.is_empty() {
            let _ = writeln!(out, "\nLag log");
            for event in &self.events {
                let _ = writeln!(
                    out,
                    "{}  {:<16} {}",
                    event.clock,
                    judge::blame_name(event.blame, self.path.link),
                    event.describe()
                );
            }
        }
        out
    }
}

pub fn show_ms(ms: Option<f32>) -> String {
    match ms {
        None => "-".into(),
        Some(ms) if ms < 1.0 => "<1 ms".into(),
        Some(ms) => format!("{ms:.0} ms"),
    }
}

pub fn clock() -> String {
    let (.., h, m, s) = win::local_time();
    format!("{h:02}:{m:02}:{s:02}")
}

#[cfg(test)]
mod tests {
    use super::Reading::{Absent, Lost, Ms};
    use super::*;

    fn session() -> Session {
        Session::new(crate::demo::path("wifi").unwrap())
    }

    #[test]
    fn close_spikes_become_one_event() {
        let good = [Ms(2.0), Ms(8.0), Ms(15.0), Absent];
        let bad = [Ms(150.0), Ms(160.0), Ms(170.0), Absent];
        let gone = [Lost, Lost, Lost, Absent];
        let mut s = session();
        for tick in [good, good, good, good, good, bad, good, good, gone] {
            s.push(tick, "12:00:00".into());
        }
        assert_eq!(s.events.len(), 1);
        assert_eq!(s.events[0].describe(), "4s, up to 170 ms, 1 lost");
        for tick in [good, good, good, good, bad] {
            s.push(tick, "12:00:09".into());
        }
        assert_eq!(s.events.len(), 2);
    }

    #[test]
    fn report_says_who_is_to_blame() {
        let mut s = session();
        for _ in 0..20 {
            s.push([Ms(2.0), Ms(8.0), Ms(15.0), Absent], "12:00:00".into());
        }
        for _ in 0..5 {
            s.push([Ms(2.0), Lost, Lost, Absent], "12:00:20".into());
        }
        let report = s.report();
        assert!(report.contains("NOT YOUR WI-FI. IT'S THE LINE TO YOUR ISP"));
        assert!(report.contains("5 of 25 checks had lag."));
        assert!(report.contains("12:00:20  line to ISP      5s, 5 lost"));
    }

    #[test]
    fn best_anchor_wins() {
        assert_eq!(better(Lost, Ms(9.0)), Ms(9.0));
        assert_eq!(better(Ms(12.0), Ms(9.0)), Ms(9.0));
        assert_eq!(better(Absent, Lost), Lost);
    }

    #[test]
    fn home_addresses() {
        assert!(is_home_address(Ipv4Addr::new(192, 168, 1, 1)));
        assert!(!is_home_address(Ipv4Addr::new(100, 64, 0, 1)));
        assert!(!is_home_address(Ipv4Addr::new(10, 20, 0, 1)));
    }
}
