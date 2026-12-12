// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Made-up gateway statistics for --demo, and the --demo-open=gateway-stats-* values
//! that force every state of the section (empty, offline, auth failed, 50 rows, a
//! spike, no traffic). Addresses are documentation ranges, names example ones.

use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{App, Context, Entity};
use session::remote::stats::{Bytes, ConnStat, DAYS, DayTotal, GatewayStats, MINUTES, SECONDS};
use session::remote::stats_view::Range;

use super::Section;
use super::gateway_stats::StatsView;
use crate::state::Shell;

const KB: u64 = 1024;

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// A smooth wave with some ripple, `t` in samples.
fn wave(t: u64, period: f64, base: f64, amp: f64) -> u64 {
    let x = t as f64 / period * std::f64::consts::TAU;
    let ripple = ((t * 7919) % 13) as f64 / 13.0;
    (base + amp * x.sin().abs() + amp * 0.3 * ripple).max(0.0) as u64
}

fn conn(i: u64, user: &str, peer: &str, now: u64, long_name: bool) -> ConnStat {
    let account = if long_name {
        format!(
            "acct-{:08x}",
            0x1a2b_3c4d_u64.wrapping_mul(i + 3) & 0xffff_ffff
        )
    } else {
        format!("acct-{:08x}", 0x5e6f_7a8b_u64 + i * 0x1111)
    };
    ConnStat {
        user: user.to_owned(),
        account,
        peer: peer.to_owned(),
        since: now.saturating_sub(300 + i * 1789),
        bytes: Bytes::new(2_300 * KB * (i + 1), 41_000 * KB * (i + 2)),
        rate: Bytes::new(
            wave(i, 5.0, 1_500.0, 6_000.0),
            wave(i + 2, 5.0, 20_000.0, 90_000.0),
        ),
        name: String::new(),
    }
}

/// The filled demo: three connections and a day with a busy morning.
fn filled(now: u64, conns: Vec<ConnStat>) -> GatewayStats {
    let per_second = (0..SECONDS as u64)
        .map(|t| {
            Bytes::new(
                wave(t, 90.0, 800.0, 9_000.0),
                wave(t, 90.0, 8_000.0, 160_000.0),
            )
        })
        .collect();
    let per_minute = (0..MINUTES as u64)
        .map(|t| {
            let busy = if (480..1020).contains(&((t + 600) % 1440)) {
                1.0
            } else {
                0.15
            };
            Bytes::new(
                (wave(t, 240.0, 30_000.0, 400_000.0) as f64 * busy) as u64,
                (wave(t, 240.0, 300_000.0, 6_000_000.0) as f64 * busy) as u64,
            )
        })
        .collect();
    let today = now / 86_400;
    let per_day: Vec<DayTotal> = (0..DAYS as u64)
        .rev()
        .filter(|back| back % 7 != 5 && back % 7 != 6)
        .map(|back| DayTotal {
            day: today - back,
            bytes: Bytes::new(
                wave(back, 11.0, 60.0, 140.0) * KB * KB,
                wave(back, 11.0, 900.0, 2_400.0) * KB * KB,
            ),
        })
        .collect();
    // started three days ago: the last days together, so the totals agree
    let since_start = per_day
        .iter()
        .filter(|d| d.day + 3 >= today)
        .fold(Bytes::default(), |a, d| a.plus(d.bytes));
    GatewayStats {
        now,
        started: now - 3 * 86_400 - 7_200,
        served: 27,
        conns,
        per_second,
        per_minute,
        per_day,
        since_start,
    }
}

fn three(now: u64) -> Vec<ConnStat> {
    vec![
        conn(0, "demo", "192.0.2.10", now, false),
        conn(
            1,
            "demo",
            "2001:db8:85a3:8d3:1319:8a2e:370:7348",
            now,
            false,
        ),
        conn(2, "office.example", "198.51.100.23", now, false),
    ]
}

/// The view for a variant; None is the normal filled one.
pub fn view(kind: Option<&str>) -> StatsView {
    let now = now();
    let stats = match kind.unwrap_or("") {
        "offline" => {
            return StatsView::Offline(
                "Cannot reach the gateway at gateway.example.com:9443. Is the machine on, and \
                 kopermail-gateway started there? (connection refused)"
                    .into(),
            );
        }
        "auth" => {
            return StatsView::AuthFailed(
                "The gateway refused the sign-in: wrong user name or password".into(),
            );
        }
        "old" => {
            return StatsView::Refused(
                "Gateway: this gateway has no statistics yet, update kopermail-gateway on that machine"
                    .into(),
            );
        }
        "notset" => return StatsView::NotSetUp,
        "loading" => return StatsView::Loading,
        // a idle gateway: no one connected, but history from earlier
        "empty" => GatewayStats {
            per_second: vec![Bytes::default(); SECONDS],
            ..filled(now, Vec::new())
        },
        "zero" => GatewayStats {
            now,
            started: now - 600,
            per_second: vec![Bytes::default(); SECONDS],
            per_minute: vec![Bytes::default(); MINUTES],
            ..GatewayStats::default()
        },
        "spike" => {
            let mut s = filled(now, three(now));
            let n = s.per_second.len();
            s.per_second[n - 40] = Bytes::new(3 * KB * KB * KB, 9 * KB * KB * KB);
            s.per_minute[MINUTES - 100] = Bytes::new(50 * KB * KB * KB, 400 * KB * KB * KB);
            if let Some(d) = s.per_day.iter_mut().rev().nth(3) {
                d.bytes = Bytes::new(2 * KB * KB * KB * KB, 9 * KB * KB * KB * KB);
            }
            s
        }
        "many" => {
            let conns = (0..50)
                .map(|i| {
                    let peer = if i % 3 == 0 {
                        format!("2001:db8:ffff:{i:x}:abcd:ef01:2345:{:x}", 0x6789 + i)
                    } else {
                        format!("203.0.113.{}", 10 + i)
                    };
                    let user = if i % 5 == 0 {
                        "a.very.long.user.name.example_32".to_owned()
                    } else {
                        format!("user{i}")
                    };
                    conn(i, &user, &peer, now, true)
                })
                .collect();
            filled(now, conns)
        }
        _ => filled(now, three(now)),
    };
    StatsView::Ready(Box::new(stats))
}

/// --demo-open=gateway-stats[-variant][-24h|-30d]
pub(crate) fn run(s: &mut Shell, open: &str, _cx: &mut Context<Shell>) -> bool {
    let Some(rest) = open.strip_prefix("gateway-stats") else {
        return false;
    };
    let (rest, range) = match rest {
        r if r.ends_with("-24h") => (&r[..r.len() - 4], Range::Day),
        r if r.ends_with("-30d") => (&r[..r.len() - 4], Range::Month),
        r => (r, Range::TenMinutes),
    };
    let kind = rest.strip_prefix('-');
    if kind != Some("notset") {
        let g = settings::Gateway {
            id: settings::LEGACY_GATEWAY_ID.into(),
            name: "Demo gateway".into(),
            address: "gateway.example.com:9443".into(),
            user: "demo".into(),
            fingerprint: ["AB"; 32].join(":"),
            accounts: Vec::new(),
        };
        s.settings.general.default_gateway = Some(g.id.clone());
        s.settings.general.gateways = vec![g];
    }
    s.gateway_stats.range = range;
    s.gateway_stats.demo_kind = kind.map(str::to_owned);
    true
}

pub(crate) fn with_window(shell: &Entity<Shell>, open: &str, cx: &mut App) {
    if !open.starts_with("gateway-stats") {
        return;
    }
    let handle = shell.read(cx).main_window;
    let shell = shell.clone();
    let _ = handle.update(cx, |_, window, cx| {
        shell.update(cx, |s, cx| s.open_section(Section::Gateway, window, cx));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_variant_makes_a_view() {
        for k in [
            "", "offline", "auth", "old", "notset", "loading", "empty", "zero", "spike", "many",
        ] {
            let v = view(Some(k));
            if let StatsView::Ready(s) = v {
                assert_eq!(s.per_second.len(), SECONDS, "{k}");
                assert!(s.per_day.len() <= DAYS, "{k}");
            }
        }
        let StatsView::Ready(many) = view(Some("many")) else {
            panic!("many")
        };
        assert_eq!(many.conns.len(), 50);
        assert!(many.conns.iter().all(|c| !c.peer.is_empty()));
    }
}
