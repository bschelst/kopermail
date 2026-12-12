// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Test tool, not shipped: signs in at a gateway as kopermail does and makes traffic
//! that goes up and down, for a look at the statistics of the gateway.
//! GW_ADDR, GW_FP, GW_USER, GW_PASS, GW_LABEL and GW_SECS from the environment.

use std::time::{Duration, Instant};

use serde_json::json;
use session::remote::{GatewayTarget, connect};

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    let env = |k: &str| std::env::var(k).map_err(|_| anyhow::anyhow!("{k} not set"));
    let target = GatewayTarget {
        address: env("GW_ADDR")?,
        fingerprint: env("GW_FP")?,
        user: env("GW_USER")?,
        password: session::Secret::new(env("GW_PASS")?),
        client: String::new(),
        account: String::new(),
    };
    let label = env("GW_LABEL").unwrap_or_else(|_| "loadtest".into());
    let secs: u64 = env("GW_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(120);
    let (cdp, _events, _browser) = connect(&target, &label, true, session::START_URL).await?;
    let targets = cdp.call("Target.getTargets", json!({}), None).await?;
    let page = targets["targetInfos"]
        .as_array()
        .and_then(|l| l.iter().find(|t| t["type"] == "page"))
        .and_then(|t| t["targetId"].as_str())
        .ok_or_else(|| anyhow::anyhow!("no page"))?
        .to_owned();
    let att = cdp
        .call("Target.attachToTarget", json!({"targetId": page, "flatten": true}), None)
        .await?;
    let sid = att["sessionId"].as_str().unwrap_or_default().to_owned();
    let start = Instant::now();
    while start.elapsed().as_secs() < secs {
        let t = start.elapsed().as_secs_f64();
        // a wave with bursts, so the graph has something to show
        let kb = (40.0 + 35.0 * (t / 9.0).sin() + if (t as u64) % 17 < 2 { 120.0 } else { 0.0 }) as usize;
        let expr = format!("'x'.repeat({})", kb * 1024 / 4);
        // a slow page is no reason to stop, the next call tries again
        if let Err(e) = cdp.call("Runtime.evaluate", json!({"expression": expr}), Some(&sid)).await {
            eprintln!("evaluate: {e:#}");
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    println!("done after {secs} s");
    Ok(())
}
