//! Simulated connections, for trying the interface without a bad connection.

use std::net::Ipv4Addr;

use crate::judge::{Reading, Tick, HOPS, ISP, NET, ROUTER, SERVER};
use crate::session::{Path, Probe};
use crate::win::Link;

pub fn path(kind: &str) -> Option<Path> {
    if !["wifi", "isp", "server"].contains(&kind) {
        return None;
    }
    let probe = |a, b, c, d| Probe::simulated(Ipv4Addr::new(a, b, c, d));
    Some(Path {
        link: Link::Wifi,
        adapter: "Demo adapter".into(),
        router: Some(probe(192, 168, 1, 1)),
        isp: Some(probe(203, 0, 113, 1)),
        server: Some(("game.example".into(), probe(198, 51, 100, 7))),
        demo: true,
    })
}

pub struct Demo {
    /// The first hop that shows the lag.
    culprit: usize,
    step: u32,
    seed: u32,
}

impl Demo {
    pub fn new(kind: &str) -> Self {
        Demo {
            culprit: match kind {
                "isp" => ISP,
                "server" => SERVER,
                _ => ROUTER,
            },
            step: 0,
            seed: 0x2F6E_2B1D,
        }
    }

    fn random(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        (self.seed % 1000) as f32 / 1000.0
    }

    pub fn next(&mut self) -> Tick {
        self.step += 1;
        let lagging = matches!(self.step % 23, 9..=13 | 18);
        let lost = lagging && self.random() < 0.3;
        let delay = 90.0 + self.random() * 160.0;
        let usual: [f32; HOPS] = [2.0, 9.0, 14.0, 31.0];
        std::array::from_fn(|hop| {
            let ms = usual[hop] + self.random() * (1.5 + hop as f32);
            if !lagging || hop < self.culprit {
                Reading::Ms(ms)
            } else if lost && hop >= NET.min(self.culprit) {
                Reading::Lost
            } else {
                Reading::Ms(ms + delay)
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::judge::{verdict, Blame, Outcome};
    use crate::session::Session;

    #[test]
    fn each_demo_blames_the_right_place() {
        for (kind, blame) in [
            ("wifi", Blame::Home),
            ("isp", Blame::Isp),
            ("server", Blame::Server),
        ] {
            let mut demo = Demo::new(kind);
            let mut session = Session::new(path(kind).unwrap());
            for _ in 0..200 {
                session.push(demo.next(), String::new());
            }
            let found = verdict(&session.blames).outcome;
            assert_eq!(found, Outcome::Culprit(blame), "{kind}");
        }
    }
}
