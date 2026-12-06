//! `describe_cron` against `describeCron` (`lib/shared/cron.ts`, cronstrue
//! 3.14.0): the fixture is recorded by `rust/scripts/cron-describe-golden.mjs`.

use claudius_schedule::describe::describe_cron;
use serde_json::Value;

#[test]
fn describe_cron_matches_cronstrue() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/describe_cron.json")).expect("fixture parses");
    let cases = fixture.as_array().expect("an array of cases");
    assert!(cases.len() >= 150, "only {} cases", cases.len());
    let mismatches: Vec<String> = cases
        .iter()
        .filter_map(|case| {
            let cron = case["cron"].as_str().expect("cron");
            let want = case["out"].as_str().expect("out");
            let got = describe_cron(cron);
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
