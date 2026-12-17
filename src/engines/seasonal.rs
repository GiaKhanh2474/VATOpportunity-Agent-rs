use super::{desc, finish};
use crate::config::config;
use crate::evidence::{scope_segments, Evidence, Formula, Metric, ToolResult};
use crate::gates::{cell_gate, combine, GateResult};
use crate::months::{abbr, month_str};
use crate::store::{seg, Store};
use serde_json::{json, Map, Value};
use std::time::Instant;

pub const TOOL: &str = "detect_seasonal";

pub fn year_windows(store: &Store) -> [(i32, i32); 3] {
    let end = store.windows.as_of;
    [(end - 35, end - 24), (end - 23, end - 12), (end - 11, end)]
}

fn mean(v: &[f64]) -> f64 {
    v.iter().sum::<f64>() / v.len() as f64
}

pub fn detect_seasonal(store: &Store, regions: &[String], categories: &[String], top_k: Option<usize>) -> ToolResult {
    let t0 = Instant::now();
    let cfg = config();
    let sc = &cfg.seasonal;
    let years = year_windows(store);
    let stats: Vec<_> = years.iter().map(|y| store.window_stats(y.0, y.1)).collect();
    let monthly = store.monthly();
    let labels = ["training year 1", "training year 2", "holdout year"];
    let ystr = |y: (i32, i32)| [month_str(y.0), month_str(y.1)];
    let full = [store.qa.first_month.clone(), store.qa.last_month.clone()];
    let mut evidence = Vec::new();

    for (region, category) in scope_segments(regions, categories) {
        let key = seg(&region, &category);
        let gates: Vec<GateResult> =
            (0..3).map(|i| cell_gate(stats[i].get(&key), cfg, labels[i])).collect();
        let gate = combine(&gates);
        let mut ev = Evidence::new(TOOL, &store.dataset_version, &cfg.metric_version, &region, &category);
        ev.windows.insert("training".into(), [month_str(years[0].0), month_str(years[1].1)]);
        ev.windows.insert("holdout".into(), ystr(years[2]));
        ev.eligibility = gate.eligibility;
        ev.quality_flags = gate.flags.clone();
        ev.reasons = gate.reasons.clone();
        for y in years {
            ev.trace("window_stats", &ystr(y));
        }
        ev.trace("monthly", &full);

        if gate.ok() {
            let series = monthly.get(&key);
            let s = |m: i32| series.and_then(|s| s.get(&m)).map_or(0.0, |a| a.value);
            let vals: Vec<Vec<f64>> = years.iter().map(|y| (0..12).map(|i| s(y.0 + i)).collect()).collect();
            let means: Vec<f64> = vals.iter().map(|v| mean(v)).collect();
            let idx: Vec<Vec<f64>> = vals.iter().zip(&means).map(|(v, m)| v.iter().map(|x| x / m).collect()).collect();
            let s_m: Vec<f64> = (0..12).map(|i| (idx[0][i] + idx[1][i]) / 2.0).collect();
            let names: Vec<&str> = (0..12).map(|i| abbr(years[0].0 + i)).collect();
            let peaks: Vec<usize> = (0..12)
                .filter(|&i| s_m[i] >= sc.min_index && idx[0][i] > sc.min_year_index && idx[1][i] > sc.min_year_index)
                .collect();
            let recurred: Vec<(usize, bool)> = peaks.iter().map(|&i| (i, idx[2][i] > sc.min_year_index)).collect();
            for &i in &peaks {
                let mn = names[i];
                ev.metrics.push(
                    Metric::new(&format!("seasonal_index_{mn}"), &format!("Seasonal index S for {mn} (training mean)"),
                                Formula::Mean, s_m[i], "index (1 = average month)")
                        .comps(vec![idx[0][i], idx[1][i]]),
                );
                for (y, (tag, lab)) in [("train1", "training year 1"), ("train2", "training year 2"), ("holdout", "holdout year")]
                    .iter()
                    .enumerate()
                {
                    ev.metrics.push(
                        Metric::new(&format!("{tag}_index_{mn}"), &format!("{mn} index, {lab}"), Formula::Ratio,
                                    idx[y][i], "index")
                            .frac(vals[y][i], means[y]),
                    );
                }
            }
            let mae_s: Vec<f64> = (0..12).map(|i| (s_m[i] - idx[2][i]).abs()).collect();
            let mae_flat: Vec<f64> = (0..12).map(|i| (1.0 - idx[2][i]).abs()).collect();
            ev.metrics.push(
                Metric::new("holdout_mae_seasonal", "Holdout MAE of seasonal profile", Formula::Mean, mean(&mae_s),
                            "index points")
                    .comps(mae_s.clone()),
            );
            ev.metrics.push(
                Metric::new("holdout_mae_flat", "Holdout MAE of flat (no-season) baseline", Formula::Mean,
                            mean(&mae_flat), "index points")
                    .comps(mae_flat.clone()),
            );
            let max_index = if peaks.is_empty() {
                s_m.iter().cloned().fold(f64::MIN, f64::max)
            } else {
                peaks.iter().map(|&i| s_m[i]).fold(f64::MIN, f64::max)
            };
            let mut rec_map = Map::new();
            for (i, r) in &recurred {
                rec_map.insert(names[*i].to_string(), json!(r));
            }
            ev.extra.insert("peak_months".into(), json!(peaks.iter().map(|&i| names[i]).collect::<Vec<_>>()));
            ev.extra.insert("recurred".into(), Value::Object(rec_map));
            ev.extra.insert("max_index".into(), json!(max_index));
            ev.series.insert("month_names".into(), json!(names));
            ev.series.insert("train1".into(), json!(idx[0]));
            ev.series.insert("train2".into(), json!(idx[1]));
            ev.series.insert("holdout".into(), json!(idx[2]));
            ev.series.insert("seasonal_index".into(), json!(s_m));
            if !peaks.is_empty() && recurred.iter().all(|(_, r)| *r) {
                ev.candidate = true;
                ev.quality_flags.push("RECURRED_IN_HOLDOUT".into());
            } else if !peaks.is_empty() {
                ev.quality_flags.push("NOT_RECURRED_IN_HOLDOUT".into());
                ev.reasons.push("Training-year peak did not recur in the holdout year.".into());
            } else {
                ev.reasons.push(format!(
                    "No month with S ≥ {} and index > 1 in both training years.",
                    sc.min_index
                ));
            }
            ev.caveats.push("Within-year normalisation reduces level shifts but not holiday timing or price effects. \
                             Use as a planning window, not a guaranteed forecast.".into());
        }
        evidence.push(ev);
    }

    finish(
        TOOL,
        evidence,
        |a, b| desc(max_index(a), max_index(b)),
        regions,
        categories,
        top_k,
        "validated seasonal candidate(s)",
        "No segment in scope has three complete eligible years.",
        t0,
    )
}

pub fn max_index(e: &Evidence) -> f64 {
    e.extra.get("max_index").and_then(|v| v.as_f64()).unwrap_or(0.0)
}

pub fn peak_months(e: &Evidence) -> Vec<String> {
    e.extra
        .get("peak_months")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default()
}
