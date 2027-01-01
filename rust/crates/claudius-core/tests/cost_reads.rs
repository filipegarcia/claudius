//! GP40: after one transcript grows, the cost pages read that transcript
//! only: not the folder's other ones, and not the cache file. Debug builds
//! only: a release build doesn't count its reads.
#![cfg(all(unix, debug_assertions))]

use std::path::PathBuf;
use std::time::Instant;

use claudius_core::cost_aggregate::{self, Clock};
use claudius_core::litellm_pricing::PricingTable;
use claudius_core::{js_string, paths, read_meter};
use jiff::tz::TimeZone;
use serde_json::json;

const CHATS: usize = 12;
const TURNS: usize = 300;

fn turn(id: &str) -> String {
    format!(
        "{{\"type\":\"assistant\",\"timestamp\":\"2001-02-03T04:05:06Z\",\"requestId\":\"r-{id}\",\"costUSD\":0.5,\"message\":{{\"id\":\"{id}\",\"model\":\"m\",\"usage\":{{\"input_tokens\":1024,\"output_tokens\":12}}}}}}\n"
    )
}

#[test]
fn an_append_reads_one_transcript() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    assert!(paths::set_home_override(root.join("home")));
    assert!(paths::set_config_dir_override(root.join("config")));
    let projects = root.join("home/.claude/projects");
    let dir = projects.join("-p");
    std::fs::create_dir_all(&dir).unwrap();
    let files: Vec<PathBuf> = (0..CHATS)
        .map(|i| {
            let file = dir.join(format!("c{i}.jsonl"));
            let text: String = (0..TURNS).map(|n| turn(&format!("{i}-{n}"))).collect();
            std::fs::write(&file, text).unwrap();
            read_meter::watch(&file);
            file
        })
        .collect();
    let cache = dir.join(cost_aggregate::CACHE_FILE);
    read_meter::watch(&cache);
    let clock = Clock {
        now_ms: 981_763_200_000.0, // 2001-02-10
        tz: TimeZone::UTC,
    };
    let table = PricingTable::normalize(&json!({}));
    let table = std::sync::Arc::new(table);
    let report = || {
        let at = Instant::now();
        let out = cost_aggregate::aggregate("/p", &clock, &mut || table.clone()).unwrap();
        eprintln!("aggregated in {:?}", at.elapsed());
        js_string::stringify(&out)
    };
    let opened = || -> Vec<usize> {
        let whole = |f: &PathBuf| read_meter::take(f).whole > 0;
        (0..CHATS).filter(|i| whole(&files[*i])).collect()
    };
    report();
    assert_eq!(opened().len(), CHATS);
    report();
    assert_eq!(opened(), Vec::<usize>::new());
    for (round, chat) in [7, 7, 3].into_iter().enumerate() {
        read_meter::take(&cache);
        let mut f = std::fs::File::options()
            .append(true)
            .open(&files[chat])
            .unwrap();
        std::io::Write::write_all(&mut f, turn(&format!("new-{round}")).as_bytes()).unwrap();
        let warm = report();
        let read = read_meter::take(&cache);
        eprintln!("cache file: {read:?}");
        assert_eq!(opened(), [chat]);
        assert_eq!(read.whole, 0, "{read:?}");
        // What a run that remembers nothing gives, and writes.
        let wrote = std::fs::read_to_string(&cache).unwrap();
        std::fs::write(&cache, &wrote).unwrap();
        assert_eq!(report(), warm);
        assert_eq!(std::fs::read_to_string(&cache).unwrap(), wrote);
        std::fs::remove_file(&cache).unwrap();
        assert_eq!(report(), warm);
        assert_eq!(std::fs::read_to_string(&cache).unwrap(), wrote);
        opened();
    }
}
