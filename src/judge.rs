//! Decides where lag starts. Pure logic, no I/O.
//!
//! The rule: lag only counts when it reaches the internet (or the chosen
//! server). It is then blamed on the first hop that shows it too. A router that
//! drops pings while everything behind it is fine is just busy, not broken.

use crate::win::Link;

pub const ROUTER: usize = 0;
pub const ISP: usize = 1;
pub const NET: usize = 2;
pub const SERVER: usize = 3;
pub const HOPS: usize = 4;

/// Extra milliseconds over the usual ping that a game or call would notice.
pub const SPIKE_MS: f32 = 50.0;
/// Share of bad checks below which the connection counts as fine.
const FINE_SHARE: f32 = 0.02;
const BASELINE_WINDOW: usize = 300;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Reading {
    /// This hop is not being measured.
    Absent,
    Lost,
    Ms(f32),
}

pub type Tick = [Reading; HOPS];
pub type Baselines = [f32; HOPS];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Blame {
    Clear,
    /// Between this PC and the router.
    Home,
    /// Between the router and the provider's first router.
    Isp,
    /// Somewhere past the router; the provider's router could not be found.
    PastRouter,
    /// Past the provider's first router.
    Upstream,
    Server,
    /// The router does not answer, so home and provider cannot be told apart.
    Unknown,
}

pub const CULPRITS: [Blame; 6] = [
    Blame::Home,
    Blame::Isp,
    Blame::PastRouter,
    Blame::Upstream,
    Blame::Server,
    Blame::Unknown,
];

/// The usual ping of one hop: the 20th percentile of recent replies.
pub fn baseline(ticks: &[Tick], hop: usize) -> f32 {
    let recent = &ticks[ticks.len().saturating_sub(BASELINE_WINDOW)..];
    let mut good = replies(recent, hop);
    if good.is_empty() {
        return 0.0;
    }
    good.sort_by(f32::total_cmp);
    good[good.len() / 5]
}

pub fn baselines(ticks: &[Tick]) -> Baselines {
    std::array::from_fn(|hop| baseline(ticks, hop))
}

fn replies(ticks: &[Tick], hop: usize) -> Vec<f32> {
    ticks
        .iter()
        .filter_map(|t| match t[hop] {
            Reading::Ms(ms) => Some(ms),
            _ => None,
        })
        .collect()
}

pub fn excess(reading: Reading, base: f32) -> f32 {
    match reading {
        Reading::Absent => 0.0,
        Reading::Lost => f32::INFINITY,
        Reading::Ms(ms) => ms - base,
    }
}

pub fn blame(tick: &Tick, base: &Baselines) -> Blame {
    let over = |hop: usize| excess(tick[hop], base[hop]);
    let net = over(NET);
    if net < SPIKE_MS {
        return if over(SERVER) >= SPIKE_MS {
            Blame::Server
        } else {
            Blame::Clear
        };
    }
    // A hop is implicated when it shows at least half of the delay.
    let share = if net.is_infinite() {
        SPIKE_MS
    } else {
        net * 0.5
    };
    if tick[ROUTER] == Reading::Absent {
        Blame::Unknown
    } else if over(ROUTER) >= share {
        Blame::Home
    } else if tick[ISP] == Reading::Absent {
        Blame::PastRouter
    } else if over(ISP) >= share {
        Blame::Isp
    } else {
        Blame::Upstream
    }
}

pub struct Stats {
    pub typical: Option<f32>,
    pub worst: Option<f32>,
    pub loss_percent: f32,
}

pub fn stats(ticks: &[Tick], hop: usize) -> Stats {
    let mut good = replies(ticks, hop);
    let lost = ticks.iter().filter(|t| t[hop] == Reading::Lost).count();
    let sent = good.len() + lost;
    good.sort_by(f32::total_cmp);
    Stats {
        typical: good.get(good.len() / 2).copied(),
        worst: good.last().copied(),
        loss_percent: if sent == 0 {
            0.0
        } else {
            lost as f32 * 100.0 / sent as f32
        },
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Outcome {
    TooEarly,
    Fine,
    Culprit(Blame),
    Mixed,
}

pub struct Verdict {
    pub outcome: Outcome,
    pub bad: usize,
    pub total: usize,
}

pub fn verdict(blames: &[Blame]) -> Verdict {
    let total = blames.len();
    let bad = blames.iter().filter(|b| **b != Blame::Clear).count();
    let count = |c: Blame| blames.iter().filter(|b| **b == c).count();
    let outcome = if total < 5 {
        Outcome::TooEarly
    } else if (bad as f32) < total as f32 * FINE_SHARE {
        Outcome::Fine
    } else {
        let top = CULPRITS
            .into_iter()
            .max_by_key(|c| count(*c))
            .unwrap_or(Blame::Unknown);
        if count(top) as f32 >= bad as f32 * 0.6 {
            Outcome::Culprit(top)
        } else {
            Outcome::Mixed
        }
    };
    Verdict {
        outcome,
        bad,
        total,
    }
}

impl Verdict {
    pub fn title(&self, link: Link) -> &'static str {
        let wifi = link == Link::Wifi;
        match self.outcome {
            Outcome::TooEarly => "CHECKING...",
            Outcome::Fine => "NO LAG RIGHT NOW",
            Outcome::Mixed => "MORE THAN ONE PROBLEM",
            Outcome::Culprit(blame) => match (blame, link) {
                (Blame::Home, Link::Wifi) => "OK, IT IS YOUR WI-FI (OR ROUTER)",
                (Blame::Home, Link::Wired) => "IT'S YOUR ROUTER OR CABLE",
                (Blame::Home, Link::Other) => "IT'S YOUR FIRST HOP (VPN?)",
                (Blame::Isp, _) if wifi => "NOT YOUR WI-FI. IT'S THE LINE TO YOUR ISP",
                (Blame::Isp, _) => "NOT YOUR ROUTER. IT'S THE LINE TO YOUR ISP",
                (Blame::PastRouter, _) if wifi => "NOT YOUR WI-FI. IT'S PAST YOUR ROUTER",
                (Blame::PastRouter, _) => "NOT YOUR ROUTER. IT'S PAST IT",
                (Blame::Upstream, _) if wifi => "NOT YOUR WI-FI. IT'S FURTHER OUT",
                (Blame::Upstream, _) => "NOT YOUR ROUTER. IT'S FURTHER OUT",
                (Blame::Server, _) if wifi => "NOT YOUR WI-FI. IT'S THE SERVER",
                (Blame::Server, _) => "NOT YOUR ROUTER. IT'S THE SERVER",
                (Blame::Unknown | Blame::Clear, _) => "THERE IS LAG, BUT I CAN'T PLACE IT",
            },
        }
    }

    /// What was seen, and what to try next.
    pub fn advice(&self) -> [&'static str; 2] {
        match self.outcome {
            Outcome::TooEarly => ["Collecting the first few checks.", ""],
            Outcome::Fine => [
                "Every step of the way is answering normally.",
                "Leave this open while you play. It will catch the next spike.",
            ],
            Outcome::Mixed => [
                "Lag is starting in different places at different times.",
                "Fix your own side first: plug in a cable and check again.",
            ],
            Outcome::Culprit(blame) => match blame {
                Blame::Home => [
                    "The lag is already there between this PC and your router.",
                    "Try a cable. If that fixes it, it was Wi-Fi. If not, restart the router.",
                ],
                Blame::Isp => [
                    "Your router answers fine. The lag starts right after it.",
                    "Pause big uploads and downloads. Still laggy? Send your ISP the report.",
                ],
                Blame::PastRouter => [
                    "Your router answers fine. The lag starts somewhere after it.",
                    "Pause big uploads and downloads. Still laggy? Send your ISP the report.",
                ],
                Blame::Upstream => [
                    "Your router and your ISP's first router are fine. It starts after them.",
                    "Nothing to fix at home. A VPN sometimes helps by taking another route.",
                ],
                Blame::Server => [
                    "Your internet is fine. Only the server you chose is slow.",
                    "Try another region, or wait. Nothing to fix at home.",
                ],
                Blame::Unknown | Blame::Clear => [
                    "Your router doesn't answer pings, so home and ISP look the same.",
                    "Try a cable. If that fixes it, it was Wi-Fi.",
                ],
            },
        }
    }
}

pub fn blame_name(blame: Blame, link: Link) -> &'static str {
    match blame {
        Blame::Clear => "none",
        Blame::Home if link == Link::Wifi => "Wi-Fi or router",
        Blame::Home => "router or cable",
        Blame::Isp => "line to ISP",
        Blame::PastRouter => "past the router",
        Blame::Upstream => "past the ISP",
        Blame::Server => "server",
        Blame::Unknown => "can't tell",
    }
}

#[cfg(test)]
mod tests {
    use super::Reading::{Absent, Lost, Ms};
    use super::*;

    const BASE: Baselines = [2.0, 8.0, 15.0, 30.0];

    fn check(tick: Tick) -> Blame {
        blame(&tick, &BASE)
    }

    #[test]
    fn normal_pings_are_clear() {
        assert_eq!(check([Ms(3.0), Ms(9.0), Ms(18.0), Ms(33.0)]), Blame::Clear);
    }

    #[test]
    fn delay_seen_at_the_router_is_home() {
        let tick = [Ms(120.0), Ms(130.0), Ms(140.0), Ms(150.0)];
        assert_eq!(check(tick), Blame::Home);
        assert_eq!(check([Lost, Lost, Lost, Lost]), Blame::Home);
    }

    #[test]
    fn delay_after_the_router_is_the_isp_line() {
        assert_eq!(check([Ms(2.0), Ms(200.0), Ms(210.0), Absent]), Blame::Isp);
        assert_eq!(check([Ms(2.0), Lost, Lost, Lost]), Blame::Isp);
    }

    #[test]
    fn delay_after_the_isp_is_upstream() {
        assert_eq!(
            check([Ms(2.0), Ms(9.0), Ms(300.0), Absent]),
            Blame::Upstream
        );
        assert_eq!(check([Ms(2.0), Ms(9.0), Lost, Absent]), Blame::Upstream);
    }

    #[test]
    fn only_the_server_is_slow() {
        assert_eq!(check([Ms(2.0), Ms(8.0), Ms(15.0), Lost]), Blame::Server);
    }

    #[test]
    fn routers_that_ignore_pings_are_not_blamed() {
        assert_eq!(check([Lost, Lost, Ms(16.0), Ms(31.0)]), Blame::Clear);
    }

    #[test]
    fn missing_hops_are_admitted() {
        assert_eq!(check([Absent, Ms(8.0), Lost, Absent]), Blame::Unknown);
        assert_eq!(check([Ms(2.0), Absent, Lost, Absent]), Blame::PastRouter);
    }

    #[test]
    fn small_router_wobble_does_not_take_the_blame() {
        // The internet is 200 ms late; 20 ms of router noise did not cause it.
        assert_eq!(check([Ms(22.0), Ms(208.0), Ms(215.0), Absent]), Blame::Isp);
    }

    #[test]
    fn baseline_ignores_spikes_and_losses() {
        let mut ticks = vec![[Ms(2.0), Absent, Ms(10.0), Absent]; 50];
        ticks.extend(vec![[Ms(400.0), Absent, Lost, Absent]; 30]);
        assert_eq!(baselines(&ticks), [2.0, 0.0, 10.0, 0.0]);
    }

    #[test]
    fn stats_count_only_measured_checks() {
        let ticks = [
            [Ms(1.0), Absent, Lost, Absent],
            [Ms(3.0), Absent, Ms(20.0), Absent],
        ];
        assert_eq!(stats(&ticks, NET).loss_percent, 50.0);
        assert_eq!(stats(&ticks, ISP).loss_percent, 0.0);
        assert_eq!(stats(&ticks, ISP).typical, None);
        assert_eq!(stats(&ticks, ROUTER).worst, Some(3.0));
    }

    #[test]
    fn verdict_needs_enough_checks_and_enough_lag() {
        assert_eq!(verdict(&[Blame::Home; 4]).outcome, Outcome::TooEarly);
        let mut run = vec![Blame::Clear; 99];
        run.push(Blame::Isp);
        assert_eq!(verdict(&run).outcome, Outcome::Fine);
        run.extend([Blame::Isp; 5]);
        assert_eq!(verdict(&run).outcome, Outcome::Culprit(Blame::Isp));
        run.extend([Blame::Home; 6]);
        assert_eq!(verdict(&run).outcome, Outcome::Mixed);
    }
}
