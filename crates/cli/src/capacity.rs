//! `4eve capacity`: the capacity model of docs/OPERATOR.md as a calculator. Decimal units
//! (1 TB = 10^12 bytes); every input is an assumption the operator states, and the output
//! repeats the inputs and the formulas so that it can be checked by hand.

use crate::common::Out;
use four_eve_core::error::{Code, Error, Result, exit};
use serde::Serialize;

pub struct Inputs {
    pub unique_bytes: f64,
    /// (share of bytes, copies); shares sum to 1.
    pub tiers: Vec<(f64, f64)>,
    pub free_fraction: f64,
    pub link_bits_per_second: f64,
    pub utilization: f64,
    pub paths: f64,
    pub failed_fraction: f64,
    pub read_bytes_per_second: f64,
    pub scrub_window_days: f64,
    pub committed_bytes: Option<f64>,
    pub volunteer_bytes: Option<f64>,
    pub costs: Vec<(String, f64)>,
}

#[derive(Debug, Serialize)]
pub struct Model {
    pub inputs: serde_json::Value,
    pub replica_factor: f64,
    pub replica_bytes: f64,
    pub installed_bytes: f64,
    pub initial_transfer_seconds: f64,
    pub initial_transfer_days: f64,
    pub full_read_seconds_per_copy: f64,
    pub scrub_bytes_per_day: f64,
    pub commitment: Option<serde_json::Value>,
    pub monthly_costs: Option<serde_json::Value>,
    pub formulas: Vec<&'static str>,
    pub excluded: Vec<&'static str>,
}

pub fn model(i: &Inputs) -> Result<Model> {
    let share: f64 = i.tiers.iter().map(|(s, _)| s).sum();
    if (share - 1.0).abs() > 1e-9 {
        return Err(Error::new(Code::Usage, format!("tier shares must add up to 100% of bytes, not {:.4}%", share * 100.0)));
    }
    if !(0.0..1.0).contains(&i.free_fraction) || !(0.0..=1.0).contains(&i.utilization) || i.utilization == 0.0 || !(0.0..1.0).contains(&i.failed_fraction) {
        return Err(Error::new(Code::Usage, "free space and failed transfers must be below 100%, utilization above 0%"));
    }
    if i.paths < 1.0 || i.link_bits_per_second <= 0.0 || i.read_bytes_per_second <= 0.0 || i.scrub_window_days <= 0.0 {
        return Err(Error::new(Code::Usage, "links, paths, read rate and scrub window must be positive"));
    }
    let factor: f64 = i.tiers.iter().map(|(s, c)| s * c).sum();
    let replicas = i.unique_bytes * factor;
    let installed = replicas / (1.0 - i.free_fraction);
    // One copy of the unique bytes over the given paths, retransmitting what fails.
    let transfer = i.unique_bytes / (1.0 - i.failed_fraction) * 8.0 / (i.link_bits_per_second * i.utilization * i.paths);
    let commitment = match (i.committed_bytes, i.volunteer_bytes) {
        (None, None) => None,
        (c, v) => {
            let committed = c.unwrap_or(0.0);
            let volunteer = v.unwrap_or(0.0);
            Some(serde_json::json!({
                "committed_bytes": committed,
                "volunteer_bytes": volunteer,
                "committed_covers_installed": committed >= installed,
                "committed_shortfall_bytes": (installed - committed).max(0.0),
                "note": "Volunteer capacity is opportunistic and never counted toward the target.",
            }))
        }
    };
    let monthly_costs = (!i.costs.is_empty()).then(|| {
        let tb = |b: f64| b / 1e12;
        let mut lines = serde_json::Map::new();
        let mut total = 0.0;
        for (name, rate) in &i.costs {
            let (basis, amount) = match name.as_str() {
                "storage_tb_month" => ("installed TB per month", tb(installed) * rate),
                "replica_tb_month" => ("replica TB per month", tb(replicas) * rate),
                "egress_tb" => ("one full copy's egress per month (TB)", tb(i.unique_bytes) * rate),
                _ => ("fixed per month", *rate),
            };
            total += amount;
            lines.insert(name.clone(), serde_json::json!({"rate": rate, "basis": basis, "amount": amount}));
        }
        serde_json::json!({"lines": lines, "total": total, "note": "Rates are the operator's assumptions; no vendor prices are built in."})
    });
    Ok(Model {
        inputs: serde_json::json!({
            "unique_bytes": i.unique_bytes,
            "tiers": i.tiers.iter().map(|(s, c)| serde_json::json!({"share_of_bytes": s, "copies": c})).collect::<Vec<_>>(),
            "free_fraction": i.free_fraction,
            "link_bits_per_second": i.link_bits_per_second,
            "utilization": i.utilization,
            "paths": i.paths,
            "failed_fraction": i.failed_fraction,
            "read_bytes_per_second": i.read_bytes_per_second,
            "scrub_window_days": i.scrub_window_days,
        }),
        replica_factor: factor,
        replica_bytes: replicas,
        installed_bytes: installed,
        initial_transfer_seconds: transfer,
        initial_transfer_days: transfer / 86_400.0,
        full_read_seconds_per_copy: i.unique_bytes / i.read_bytes_per_second,
        scrub_bytes_per_day: replicas / i.scrub_window_days,
        commitment,
        monthly_costs,
        formulas: vec![
            "replica_factor = sum(share_of_bytes x copies)",
            "replica_bytes = unique_bytes x replica_factor",
            "installed_bytes = replica_bytes / (1 - free_fraction)",
            "initial_transfer_seconds = unique_bytes / (1 - failed_fraction) x 8 / (link_bits_per_second x utilization x paths)",
            "full_read_seconds_per_copy = unique_bytes / read_bytes_per_second",
            "scrub_bytes_per_day = replica_bytes / scrub_window_days",
        ],
        excluded: vec![
            "filesystem overhead, parity and erasure coding",
            "versions, derivatives, OCR text and indexes",
            "growth, staging space and restore destinations",
            "repair traffic after losses and physical media logistics",
        ],
    })
}

/// Parse `10%:5` or `0.1:5` into (share, copies).
pub fn parse_tier(text: &str) -> Result<(f64, f64)> {
    let (share, copies) = text.split_once(':').ok_or_else(|| Error::new(Code::Usage, format!("tier {text:?}: use SHARE:COPIES, for example 10%:5")))?;
    let share = match share.strip_suffix('%') {
        Some(p) => p.trim().parse::<f64>().map(|v| v / 100.0),
        None => share.trim().parse::<f64>(),
    }
    .map_err(|_| Error::new(Code::Usage, format!("tier {text:?}: the share is not a number")))?;
    let copies = copies.trim().parse::<f64>().map_err(|_| Error::new(Code::Usage, format!("tier {text:?}: copies is not a number")))?;
    if !(0.0..=1.0).contains(&share) || copies < 1.0 {
        return Err(Error::new(Code::Usage, format!("tier {text:?}: share must be 0-100% and copies at least 1")));
    }
    Ok((share, copies))
}

/// Parse a decimal size: plain bytes or with a unit (kB, MB, GB, TB, PB; 1000-based).
pub fn parse_bytes(text: &str) -> Result<f64> {
    let t = text.trim();
    let split = t.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(t.len());
    let (number, unit) = t.split_at(split);
    let n: f64 = number.trim().parse().map_err(|_| Error::new(Code::Usage, format!("{text:?} is not a size")))?;
    let scale = match unit.trim().to_ascii_lowercase().as_str() {
        "" | "b" => 1.0,
        "kb" => 1e3,
        "mb" => 1e6,
        "gb" => 1e9,
        "tb" => 1e12,
        "pb" => 1e15,
        other => return Err(Error::new(Code::Usage, format!("unit {other:?}: use B, kB, MB, GB, TB or PB (decimal; binary units are not accepted)"))),
    };
    Ok(n * scale)
}

fn human(bytes: f64) -> String {
    let units = [("PB", 1e15), ("TB", 1e12), ("GB", 1e9), ("MB", 1e6), ("kB", 1e3)];
    units.iter().find(|(_, s)| bytes >= *s).map_or_else(|| format!("{bytes:.0} B"), |(u, s)| format!("{:.3} {u}", bytes / s))
}

/// The command line as model inputs.
pub fn from_args(a: &crate::CapacityArgs) -> Result<Inputs> {
    let unique_bytes = match (&a.unique, a.files, &a.average) {
        (Some(u), _, _) => parse_bytes(u)?,
        (None, Some(n), Some(avg)) => n * parse_bytes(avg)?,
        _ => return Err(Error::new(Code::Usage, "give --unique, or --files with --average")),
    };
    let tiers = if a.tiers.is_empty() { vec![(1.0, 3.0)] } else { a.tiers.iter().map(|t| parse_tier(t)).collect::<Result<_>>()? };
    let costs = a
        .costs
        .iter()
        .map(|c| {
            let (name, rate) = c.split_once('=').ok_or_else(|| Error::new(Code::Usage, format!("--cost {c:?}: use NAME=RATE")))?;
            let rate = rate.trim().parse::<f64>().map_err(|_| Error::new(Code::Usage, format!("--cost {c:?}: the rate is not a number")))?;
            Ok((name.trim().to_owned(), rate))
        })
        .collect::<Result<_>>()?;
    Ok(Inputs {
        unique_bytes,
        tiers,
        free_fraction: a.free_percent / 100.0,
        link_bits_per_second: a.link_bps,
        utilization: a.utilization_percent / 100.0,
        paths: a.paths,
        failed_fraction: a.failed_percent / 100.0,
        read_bytes_per_second: parse_bytes(&a.read_rate)?,
        scrub_window_days: a.scrub_days,
        committed_bytes: a.committed.as_deref().map(parse_bytes).transpose()?,
        volunteer_bytes: a.volunteer.as_deref().map(parse_bytes).transpose()?,
        costs,
    })
}

pub fn run(i: &Inputs, out: &Out) -> Result<u8> {
    let m = model(i)?;
    out.emit(&m, || {
        let mut s = String::from("Capacity model (decimal units; every input is an assumption until measured)\n");
        s.push_str(&format!("  unique originals         {}\n", human(i.unique_bytes)));
        s.push_str(&format!("  replica factor           {:.3}\n", m.replica_factor));
        s.push_str(&format!("  replica storage          {}\n", human(m.replica_bytes)));
        s.push_str(&format!("  installed ({:.0}% kept free) {}\n", i.free_fraction * 100.0, human(m.installed_bytes)));
        s.push_str(&format!("  first full copy transfer {:.1} days ({:.0} s)\n", m.initial_transfer_days, m.initial_transfer_seconds));
        s.push_str(&format!("  full read of one copy    {:.1} days\n", m.full_read_seconds_per_copy / 86_400.0));
        s.push_str(&format!("  scrub reads per day      {}\n", human(m.scrub_bytes_per_day)));
        if let Some(c) = &m.commitment {
            s.push_str(&format!("  committed shortfall      {}\n", human(c["committed_shortfall_bytes"].as_f64().unwrap_or(0.0))));
        }
        if let Some(c) = &m.monthly_costs {
            s.push_str(&format!("  monthly cost (assumed)   {:.2}\n", c["total"].as_f64().unwrap_or(0.0)));
        }
        s.push_str("Not included: ");
        s.push_str(&m.excluded.join("; "));
        s
    });
    Ok(exit::OK)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec_example() -> Inputs {
        Inputs {
            unique_bytes: 100e6 * parse_bytes("5 MB").expect("size"),
            tiers: vec![parse_tier("10%:5").expect("tier"), parse_tier("90%:3").expect("tier")],
            free_fraction: 0.2,
            link_bits_per_second: 1e9,
            utilization: 0.7,
            paths: 1.0,
            failed_fraction: 0.0,
            read_bytes_per_second: 200e6,
            scrub_window_days: 90.0,
            committed_bytes: Some(parse_bytes("1.5 PB").expect("size")),
            volunteer_bytes: Some(parse_bytes("1 PB").expect("size")),
            costs: vec![("storage_tb_month".into(), 2.0)],
        }
    }

    #[test]
    fn the_specification_example_is_reproduced() {
        let m = model(&spec_example()).expect("model");
        assert!((m.replica_factor - 3.2).abs() < 1e-12);
        assert!((m.replica_bytes - 1.6e15).abs() < 1.0, "1.6 PB of replicas");
        assert!((m.installed_bytes - 2.0e15).abs() < 1.0, "2 PB installed with 20% free");
        assert_eq!(m.initial_transfer_days.round(), 66.0, "about 66 days at 1 Gbit/s and 70% utilization");
        let c = m.commitment.expect("commitment");
        assert_eq!(c["committed_shortfall_bytes"].as_f64().map(f64::round), Some(5e14), "volunteer capacity is never counted");
        assert_eq!(m.monthly_costs.expect("costs")["total"].as_f64().map(f64::round), Some(4000.0));
    }

    #[test]
    fn inconsistent_assumptions_are_refused() {
        let mut i = spec_example();
        i.tiers = vec![(0.5, 3.0)];
        assert_eq!(model(&i).expect_err("shares").code, Code::Usage);
        assert!(parse_bytes("5 MiB").is_err(), "binary units are refused, not converted silently");
        assert!(parse_tier("150%:2").is_err());
    }
}
