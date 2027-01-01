//! Thousands of changed files on the Git page (GF884): ticking them, and
//! their folders, takes time that grows with their number.

use std::time::{Duration, Instant};

use claudius_git::changes::{build_dir_tree, dir_checked};
use claudius_git::page::Checked;
use claudius_git::types::GitFileChange;

fn file(path: String) -> GitFileChange {
    GitFileChange {
        path,
        old_path: None,
        index: " ".into(),
        worktree: "M".into(),
        untracked: false,
    }
}

/// The time of `f` on 2,000 and 32,000 files, a file: 16 times as much work
/// each in the old lists. The best of three, for a busy machine.
fn per_file(mut f: impl FnMut(usize)) -> (Duration, Duration) {
    let mut time = |n: usize| {
        let once = |f: &mut dyn FnMut(usize)| {
            let begun = Instant::now();
            f(n);
            begun.elapsed()
        };
        (0..3).map(|_| once(&mut f)).min().unwrap() / n as u32
    };
    (time(2_000), time(32_000))
}

fn checked(n: usize) -> (Vec<String>, Checked) {
    let paths: Vec<String> = (0..n).map(|i| format!("src/module/file-{i}.rs")).collect();
    let mut checked = Checked::default();
    for p in &paths {
        checked.insert(p);
    }
    (paths, checked)
}

#[test]
fn a_tick_costs_the_same_however_many_there_are() {
    let (few, many) = per_file(|n| {
        let (paths, checked) = checked(n);
        assert!(paths.iter().all(|p| checked.contains(p)));
        assert_eq!(checked.paths(), paths, "in the order they were ticked");
    });
    eprintln!("ticks, a file: {few:?} of 2,000, {many:?} of 32,000");
    assert!(many < few * 6, "{few:?}, then {many:?}");
}

#[test]
fn a_folder_costs_the_same_however_many_there_are() {
    let (few, many) = per_file(|n| {
        let files: Vec<_> = (0..n).map(|i| file(format!("d{i}/f.rs"))).collect();
        let tree = build_dir_tree(&files);
        assert_eq!(tree.dirs.len(), n);
        assert_eq!(tree.dirs[2].path, "d2");
        assert_eq!(dir_checked(&tree, |_| true), Some(true));
    });
    eprintln!("folders, a file: {few:?} of 2,000, {many:?} of 32,000");
    assert!(many < few * 6, "{few:?}, then {many:?}");
}

#[test]
fn an_untick_keeps_the_order_of_the_rest() {
    let (_, mut checked) = checked(4);
    checked.remove("src/module/file-1.rs");
    checked.insert("src/module/file-1.rs");
    checked.insert("src/module/file-0.rs");
    let order: Vec<_> = checked
        .paths()
        .iter()
        .map(|p| p.as_bytes()[16] - b'0')
        .collect();
    assert_eq!(order, [0, 2, 3, 1]);
}
