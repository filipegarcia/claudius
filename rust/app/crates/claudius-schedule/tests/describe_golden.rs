//! `describe_cron` against `describeCron` (`lib/shared/cron.ts`, cronstrue
//! 3.14.0, over-range steps through cron-parser 5.5.0's `stringify`): the
//! fixture is recorded by `rust/scripts/cron-describe-golden.mjs`. A case
//! with a `random` ran with `Math.random()` pinned to it (cron-parser's `H`).

use claudius_schedule::describe::{describe_cron, describe_cron_seeded};
use serde_json::Value;

#[test]
fn describe_cron_matches_cronstrue() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/describe_cron.json")).expect("fixture parses");
    let cases = fixture.as_array().expect("an array of cases");
    assert!(cases.len() >= 150, "only {} cases", cases.len());
    // CC 2.1.334's over-range steps, and the hashed ones, are recorded.
    let recorded = |cron: &str| cases.iter().any(|c| c["cron"] == cron);
    assert!(recorded("*/90 9-17 * * *") && recorded("0 */30 * * *"));
    assert!(cases.iter().any(|c| c["random"].is_number()));
    let mismatches: Vec<String> = cases
        .iter()
        .filter_map(|case| {
            let cron = case["cron"].as_str().expect("cron");
            let want = case["out"].as_str().expect("out");
            let got = match case["random"].as_f64() {
                Some(random) => describe_cron_seeded(cron, random),
                None => describe_cron(cron),
            };
            (got != want).then(|| format!("{cron:?}\n    want {want:?}\n     got {got:?}"))
        })
        .collect();
    assert!(
        mismatches.is_empty(),
        "{} of {} cases differ:\n{}",
        mismatches.len(),
        cases.len(),
        mismatches.join("\n")
    );
}
