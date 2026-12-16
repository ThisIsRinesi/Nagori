//! Reviewed factual sentences, filled only by Rust from pinned evidence.
//! These are presentation templates, not new detectors or model-authored claims.
use super::*;
pub(super) const VERSION: u32 = 2;

pub(super) fn measurements(s: &serde_json::Map<String, Value>) -> Value {
    let mut value = json!({"before":s.get("before").and_then(Value::as_f64),"after":s.get("after").and_then(Value::as_f64),"unit":s.get("unit").and_then(Value::as_str).filter(|u|["share","seconds","count","minute_of_day"].contains(u))});
    // Only the recurrence denominators emitted by the shared interest detector.
    let m = s.get("measurements");
    let counts = m.and_then(|m| {
        let b = m.get("baseline_active_days")?.as_u64()?;
        let a = m.get("recent_active_days")?.as_u64()?;
        let bd = m.get("baseline_days")?.as_u64()?;
        let ad = m.get("recent_days")?.as_u64()?;
        (bd > 0 && ad > 0 && bd <= 14 && ad <= 14 && b <= bd && a <= ad).then(
            || json!({"before_active":b,"before_observed":bd,"after_active":a,"after_observed":ad,"minimum_focus_seconds":300}),
        )
    });
    if let Some(counts) = counts {
        value["recurrence"] = counts;
    }
    value
}
fn percent(n: f64) -> String {
    let value = format!("{:.1}", n * 100.0);
    format!("{}%", value.trim_end_matches('0').trim_end_matches('.'))
}

pub(super) fn frames(
    family: &str,
    names: &[String],
    measures: &Value,
    chapter: bool,
    tentative: bool,
) -> Option<Vec<String>> {
    // No synthesized relationship roles, missing baselines or zero substitutions.
    let [name] = names else {
        return None;
    };
    let prefix = if chapter {
        "One supporting observation: "
    } else {
        ""
    };
    let caution = if tentative { "An early signal: " } else { "" };
    let wrap = |text: String| format!("{prefix}{caution}{text}");
    if family == "frequent-interest"
        && let Some(r) = measures.get("recurrence")
    {
        let b = r["before_active"].as_u64()?;
        let bd = r["before_observed"].as_u64()?;
        let a = r["after_active"].as_u64()?;
        let ad = r["after_observed"].as_u64()?;
        if a * bd <= b * ad {
            return None;
        }
        return Some(vec![
            wrap(format!(
                "{name} had at least five minutes of recorded focus on {a} of {ad} later observed days, compared with {b} of {bd} earlier ones."
            )),
            wrap(format!(
                "{name} became a more regular visitor: at least five minutes of recorded focus on {a} of {ad} later observed days, versus {b} of {bd} earlier ones."
            )),
            wrap(format!(
                "Days with at least five minutes of recorded focus on {name} became more frequent—{a} of {ad} later observed days, versus {b} of {bd} earlier ones."
            )),
        ]);
    }
    if ![
        "emerging-interest",
        "growing-interest",
        "frequent-interest",
        "fading-interest",
        "foreground-share-rise",
    ]
    .contains(&family)
    {
        return None;
    }
    if measures["unit"] != "share" {
        return None;
    }
    let before = measures["before"].as_f64()?;
    let after = measures["after"].as_f64()?;
    if !before.is_finite()
        || !after.is_finite()
        || !(0.0..=1.0).contains(&before)
        || !(0.0..=1.0).contains(&after)
    {
        return None;
    }
    let fading = family == "fading-interest";
    if (fading && after >= before) || (!fading && after <= before) {
        return None;
    }
    let b = percent(before);
    let a = percent(after);
    // Rounded display values must not manufacture a visible difference.
    if b == a {
        return None;
    }
    let direction = if fading { "fell" } else { "rose" };
    let change = if fading { "smaller" } else { "larger" };
    Some(vec![
        wrap(format!(
            "{name}'s share of recorded focus {direction} from about {b} to {a} in this comparison."
        )),
        wrap(format!(
            "{name} took a {change} part of recorded focus—about {a}, compared with {b} earlier."
        )),
        wrap(format!(
            "The balance shifted for {name}: about {b} of recorded focus earlier, and {a} in the recent period."
        )),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_counts_and_rounded_shares_have_reviewed_equivalent_wording() {
        let s = json!({"before":0.08,"after":0.22,"unit":"share","measurements":{"baseline_active_days":4,"baseline_days":14,"recent_active_days":10,"recent_days":14,"private_note":"SECRET"}});
        let m = measurements(s.as_object().unwrap());
        assert!(!m.to_string().contains("SECRET"));
        assert_eq!(m["recurrence"]["minimum_focus_seconds"], 300);
        for text in frames("frequent-interest", &["Krita".into()], &m, false, false).unwrap() {
            assert!(
                text.contains("Krita") && text.contains("10 of 14") && text.contains("4 of 14")
            );
            assert!(!text.contains("motivat"));
            assert!(text.contains("at least five minutes of recorded focus"));
        }
        for text in frames("growing-interest", &["Krita".into()], &m, true, true).unwrap() {
            assert!(text.starts_with("One supporting observation: An early signal:"));
            assert!(text.contains("8%") && text.contains("22%") && text.contains("recorded focus"));
        }
    }
    #[test]
    fn missing_invalid_reversed_or_unrelated_evidence_never_becomes_a_specific_claim() {
        let name = vec!["Krita".into()];
        for m in [
            json!({}),
            json!({"before":null,"after":0.2,"unit":"share"}),
            json!({"before":1.1,"after":0.2,"unit":"share"}),
            json!({"before":0.3,"after":0.2,"unit":"share"}),
            json!({"before":0.2,"after":0.20001,"unit":"share"}),
        ] {
            assert!(frames("growing-interest", &name, &m, false, false).is_none());
        }
        let s = json!({"measurements":{"baseline_active_days":15,"baseline_days":14,"recent_active_days":10,"recent_days":14}});
        assert!(
            measurements(s.as_object().unwrap())
                .get("recurrence")
                .is_none()
        );
        assert!(frames("directed-handoff", &name, &json!({}), false, false).is_none());
        assert!(frames("growing-interest", &[], &json!({}), false, false).is_none());
        assert_eq!(percent(0.1), "10%");
        assert_eq!(percent(1.0), "100%");
        assert_eq!(percent(0.1234), "12.3%");
    }
}
