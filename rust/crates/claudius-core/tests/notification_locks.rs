//! One project's database held by something else stops only that project's
//! notifications (GF891), and the newest state is the newest count (GF938).

use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use claudius_core::db::{Mode, open_db};
use claudius_core::notification_bus::{NotificationBus, SessionEventOpts, StreamEvent};
use claudius_core::notifications_db::{NewNotification, insert_notification};
use claudius_core::paths;
use serde_json::{Value, json};

static HOME: LazyLock<tempfile::TempDir> = LazyLock::new(|| {
    let d = tempfile::tempdir().unwrap();
    assert!(paths::set_home_override(d.path().to_owned()));
    let all: Vec<Value> = ["held", "free", "counted"]
        .iter()
        .map(|n| json!({"id": format!("wks_{n}"), "name": n, "rootPath": format!("/{n}")}))
        .collect();
    let file = paths::claudius_root().join("workspaces.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, json!({"version": 1, "workspaces": all}).to_string()).unwrap();
    d
});

/// The next event of `workspace`.
fn next(
    bus: &mut claudius_core::notification_bus::NotificationSubscription,
    workspace: &str,
) -> StreamEvent {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        match bus.rx.try_recv() {
            Ok(ev) => {
                let of = match &ev {
                    StreamEvent::Notification(row) => &row.workspace_id,
                    StreamEvent::State(state) => &state.workspace_id,
                };
                if of == workspace {
                    return ev;
                }
            }
            Err(_) => assert!(Instant::now() < end, "nothing from {workspace}"),
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_held_database_stops_only_its_own_workspace() {
    LazyLock::force(&HOME);
    let bus = NotificationBus::default();
    let turn = json!({"type": "turn_status", "status": "idle"});
    for cwd in ["/held", "/free"] {
        open_db(cwd, Mode::ReadWrite).unwrap();
    }
    let db = open_db("/held", Mode::ReadWrite).unwrap();
    let (held, is_held) = std::sync::mpsc::channel();
    let holder = std::thread::spawn(move || {
        db.with(|_| {
            held.send(()).unwrap();
            std::thread::sleep(Duration::from_secs(2));
            Ok(())
        })
        .unwrap();
    });
    is_held.recv().unwrap();
    let mut sub = bus.subscribe();
    bus.record_session_event("/held", "s", &turn, SessionEventOpts::default());
    // Its flush is waiting for the database by now.
    std::thread::sleep(Duration::from_millis(200));
    let at = Instant::now();
    let ask = json!({"type": "permission_request", "requestId": "r", "toolName": "Bash"});
    bus.record_session_event("/free", "s", &ask, SessionEventOpts::default());
    let first = next(&mut sub, "wks_free");
    assert!(matches!(first, StreamEvent::Notification(_)), "{first:?}");
    assert!(matches!(next(&mut sub, "wks_free"), StreamEvent::State(_)));
    let took = at.elapsed();
    assert!(took < Duration::from_secs(1), "{took:?}");
    assert!(!holder.is_finished());
    assert!(matches!(next(&mut sub, "wks_held"), StreamEvent::State(_)));
    holder.join().unwrap();
}

#[test]
fn a_newer_state_never_has_an_older_count() {
    LazyLock::force(&HOME);
    let bus = NotificationBus::default();
    let states = Mutex::new(Vec::new());
    let insert = |n: usize| {
        let input = NewNotification {
            id: None,
            session_id: Some("s".into()),
            run_id: None,
            job_id: None,
            kind: "session_idle".into(),
            title: "t".into(),
            body: Value::Null,
            payload: None,
            request_id: json!(format!("r{n}")),
            created_at: None,
        };
        let id = || uuid::Uuid::new_v4().to_string();
        insert_notification("/counted", "wks_counted", &input, &|| 1.0, &id).unwrap();
    };
    insert(0);
    std::thread::scope(|s| {
        for t in 0..8 {
            let (bus, states, insert) = (&bus, &states, &insert);
            s.spawn(move || {
                for i in 0..150 {
                    insert(1 + t * 1000 + i);
                    let state = bus.get_workspace_state("wks_counted").unwrap().unwrap();
                    states
                        .lock()
                        .unwrap()
                        .push((state.version, state.total_unread));
                }
            });
        }
    });
    let mut states = states.into_inner().unwrap();
    states.sort_unstable();
    let older = states.windows(2).filter(|w| w[1].1 < w[0].1).count();
    assert_eq!(older, 0, "of {} states", states.len());
    assert_eq!(states.last().unwrap().1, 1 + 8 * 150);
}
