use std::fs;
use std::path::Path;

use pikko_browser_core::sleep::{MemoryUse, memory_use, same_site};
use pikko_browser_core::{Memory, SleepPolicy, TabId, TabState, read_memory};

const MIN: u64 = 60_000;
const GIB_KB: u64 = 1024 * 1024;
const NOW: u64 = 100 * MIN;

/// An awake background tab last shown `ago_ms` before [`NOW`].
fn tab(id: u32, ago_ms: u64) -> TabState {
    TabState {
        id: TabId(id),
        awake: true,
        front: false,
        last_shown_ms: NOW - ago_ms,
        playing: false,
        assistant: false,
        asks_before_close: false,
        capturing: false,
        uploading: false,
        typed: false,
        pinned: false,
        paired: false,
    }
}

fn front(id: u32) -> TabState {
    TabState {
        front: true,
        ..tab(id, 0)
    }
}

/// An 8 GB laptop with half its memory free and no pressure.
fn roomy() -> Memory {
    Memory {
        total_kb: 8 * GIB_KB,
        available_kb: 4 * GIB_KB,
        pressure_some_avg10: 0.0,
    }
}

/// An 8 GB laptop with 10% available.
fn low() -> Memory {
    Memory {
        available_kb: 8 * GIB_KB / 10,
        ..roomy()
    }
}

fn ids(v: &[TabId]) -> Vec<u32> {
    v.iter().map(|t| t.0).collect()
}

#[test]
fn policy_defaults_are_the_designs() {
    let p = SleepPolicy::default();
    assert_eq!(p.idle_ms, 600_000);
    assert_eq!(p.low_available, 0.15);
    assert_eq!(p.max_awake_8gb, 6);
}

#[test]
fn background_tab_sleeps_after_10_minutes() {
    let p = SleepPolicy::default();
    let mut tabs = vec![front(1), tab(2, 9 * MIN), tab(3, 10 * MIN)];
    assert_eq!(ids(&p.next(&tabs, &roomy(), NOW)), [3]);
    // A minute later the other one has waited 10 minutes too.
    assert_eq!(ids(&p.next(&tabs, &roomy(), NOW + MIN)), [3, 2]);
    // A tab that already sleeps isn't put to sleep again.
    tabs[2].awake = false;
    assert_eq!(ids(&p.next(&tabs, &roomy(), NOW)), Vec::<u32>::new());
}

#[test]
fn oldest_sleeps_first() {
    let p = SleepPolicy::default();
    // Listed out of order: the order of the answer is by when each was shown.
    let tabs = vec![
        tab(4, 12 * MIN),
        front(1),
        tab(2, 30 * MIN),
        tab(3, 20 * MIN),
    ];
    assert_eq!(ids(&p.next(&tabs, &roomy(), NOW)), [2, 3, 4]);
    // Memory runs low with no idle tab: the oldest one goes.
    let tabs = vec![tab(4, 2 * MIN), front(1), tab(2, 5 * MIN), tab(3, 3 * MIN)];
    assert_eq!(ids(&p.next(&tabs, &low(), NOW)), [2]);
}

#[test]
fn low_memory_sleeps_until_above_15_percent() {
    let p = SleepPolicy::default();
    let mut tabs = vec![
        front(1),
        tab(2, MIN),
        tab(3, 4 * MIN),
        tab(4, 2 * MIN),
        tab(5, 3 * MIN),
    ];
    let mut mem = low();
    // Each tab put to sleep gives back 300 MB.
    let mut slept = Vec::new();
    for _ in 0..10 {
        let next = p.next(&tabs, &mem, NOW);
        if next.is_empty() {
            break;
        }
        for id in next {
            tabs.iter_mut().find(|t| t.id == id).unwrap().awake = false;
            mem.available_kb += 300 * 1024;
            slept.push(id.0);
        }
    }
    // 10% of 8 GiB to 15% is 410 MB: two tabs, the oldest two.
    assert_eq!(slept, [3, 5]);
    assert!(mem.available_kb as f64 / mem.total_kb as f64 >= 0.15);
    // 15% available is enough.
    let at_15 = Memory {
        available_kb: (8 * GIB_KB * 15).div_ceil(100),
        ..roomy()
    };
    assert_eq!(ids(&p.next(&tabs, &at_15, NOW)), Vec::<u32>::new());
}

#[test]
fn memory_pressure_counts_as_low_memory() {
    let p = SleepPolicy::default();
    let tabs = vec![front(1), tab(2, MIN), tab(3, 2 * MIN)];
    let pressed = Memory {
        pressure_some_avg10: 25.0,
        ..roomy()
    };
    assert_eq!(ids(&p.next(&tabs, &pressed, NOW)), [3]);
    let calm = Memory {
        pressure_some_avg10: 2.0,
        ..roomy()
    };
    assert_eq!(ids(&p.next(&tabs, &calm, NOW)), Vec::<u32>::new());
}

#[test]
fn seventh_awake_tab_on_8gb_puts_one_to_sleep() {
    let p = SleepPolicy::default();
    let mut tabs: Vec<TabState> = (2..=6).map(|i| tab(i, u64::from(i) * MIN / 2)).collect();
    tabs.push(front(1));
    // Six awake: nothing to do.
    assert_eq!(ids(&p.next(&tabs, &roomy(), NOW)), Vec::<u32>::new());
    // The seventh: the oldest goes.
    tabs.push(tab(7, MIN / 4));
    assert_eq!(ids(&p.next(&tabs, &roomy(), NOW)), [6]);
    // Sleeping tabs don't count against the six.
    tabs.push(TabState {
        awake: false,
        ..tab(8, 50 * MIN)
    });
    assert_eq!(ids(&p.next(&tabs, &roomy(), NOW)), [6]);
    // A laptop that shows a little under 8 GB (the graphics take some) is an
    // 8 GB laptop.
    let shown = Memory {
        total_kb: 7 * GIB_KB + GIB_KB / 2,
        available_kb: 4 * GIB_KB,
        pressure_some_avg10: 0.0,
    };
    assert_eq!(ids(&p.next(&tabs, &shown, NOW)), [6]);
    // 16 GB keeps twice as many awake.
    let big = Memory {
        total_kb: 16 * GIB_KB,
        available_kb: 8 * GIB_KB,
        pressure_some_avg10: 0.0,
    };
    assert_eq!(ids(&p.next(&tabs, &big, NOW)), Vec::<u32>::new());
}

#[test]
fn sound_and_assistant_tabs_stay_awake() {
    let p = SleepPolicy::default();
    let tabs = vec![
        front(1),
        TabState {
            playing: true,
            ..tab(2, 40 * MIN)
        },
        TabState {
            assistant: true,
            ..tab(3, 30 * MIN)
        },
        tab(4, 20 * MIN),
    ];
    assert_eq!(ids(&p.next(&tabs, &roomy(), NOW)), [4]);
    // Low memory and nothing else to take: they still stay awake.
    assert_eq!(ids(&p.next(&tabs[..3], &low(), NOW)), Vec::<u32>::new());
}

#[test]
fn asks_before_close_stays_awake() {
    let p = SleepPolicy::default();
    let asks = TabState {
        asks_before_close: true,
        ..tab(2, 40 * MIN)
    };
    let tabs = vec![front(1), asks, tab(3, 20 * MIN)];
    assert_eq!(ids(&p.next(&tabs, &roomy(), NOW)), [3]);
    assert_eq!(ids(&p.next(&tabs[..2], &low(), NOW)), Vec::<u32>::new());
}

#[test]
fn front_tab_never_sleeps() {
    let p = SleepPolicy::default();
    // A front tab whose time is old, with memory low and eight tabs awake.
    let mut tabs = vec![TabState {
        front: true,
        ..tab(1, 90 * MIN)
    }];
    tabs.extend((2..=8).map(|i| tab(i, u64::from(i) * MIN / 10)));
    let pressed = Memory {
        pressure_some_avg10: 80.0,
        ..low()
    };
    let got = p.next(&tabs, &pressed, NOW);
    assert!(!got.contains(&TabId(1)), "{got:?}");
    assert_eq!(got.len(), 2, "two over six: {got:?}");
    // Only the front tab: nothing, whatever the memory.
    assert_eq!(ids(&p.next(&tabs[..1], &pressed, NOW)), Vec::<u32>::new());
}

#[test]
fn unknown_memory_still_sleeps_idle_tabs() {
    let p = SleepPolicy::default();
    let unknown = Memory {
        total_kb: 0,
        available_kb: 0,
        pressure_some_avg10: 0.0,
    };
    let tabs = vec![front(1), tab(2, 11 * MIN), tab(3, MIN)];
    assert_eq!(ids(&p.next(&tabs, &unknown, NOW)), [2]);
}

fn write(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

const MEMINFO_32G: &str = "MemTotal:       32768000 kB\nMemFree:         1000000 kB\n\
                           MemAvailable:   20000000 kB\nBuffers:           1000 kB\n";

#[test]
fn read_memory_takes_meminfo_and_pressure() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "proc/meminfo", MEMINFO_32G);
    write(
        root,
        "proc/pressure/memory",
        "some avg10=12.50 avg60=3.00 avg300=1.00 total=123\n\
         full avg10=4.00 avg60=1.00 avg300=0.50 total=45\n",
    );
    // A session scope without a limit.
    write(
        root,
        "proc/self/cgroup",
        "0::/user.slice/user-1000.slice/session-3.scope\n",
    );
    write(
        root,
        "sys/fs/cgroup/user.slice/user-1000.slice/session-3.scope/memory.max",
        "max\n",
    );
    let m = read_memory(&root.join("proc"));
    assert_eq!(
        m,
        Memory {
            total_kb: 32_768_000,
            available_kb: 20_000_000,
            pressure_some_avg10: 12.5,
        }
    );
}

#[test]
fn read_memory_takes_the_cgroup_limit() {
    // An 8 GB container on a 32 GB machine (the test rig's PIKKO_DOCKER_MEMORY).
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "proc/meminfo", MEMINFO_32G);
    write(
        root,
        "proc/pressure/memory",
        "some avg10=0.00 avg60=0.00 avg300=0.00 total=0\n",
    );
    write(root, "proc/self/cgroup", "0::/\n");
    write(root, "sys/fs/cgroup/memory.max", "8589934592\n");
    // 7 GiB charged, of which 1 GiB is page cache the kernel can drop.
    write(root, "sys/fs/cgroup/memory.current", "7516192768\n");
    write(
        root,
        "sys/fs/cgroup/memory.stat",
        "anon 6442450944\nfile 1073741824\ninactive_file 1073741824\nactive_file 0\n",
    );
    write(
        root,
        "sys/fs/cgroup/memory.pressure",
        "some avg10=30.00 avg60=0.00 avg300=0.00 total=1\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=0\n",
    );
    let m = read_memory(&root.join("proc"));
    assert_eq!(m.total_kb, 8 * GIB_KB);
    assert_eq!(m.available_kb, 2 * GIB_KB);
    assert_eq!(
        m.pressure_some_avg10, 30.0,
        "the cgroup's own pressure counts"
    );
}

#[test]
fn read_memory_without_files_is_unknown() {
    let dir = tempfile::tempdir().unwrap();
    let m = read_memory(&dir.path().join("proc"));
    assert_eq!(
        m,
        Memory {
            total_kb: 0,
            available_kb: 0,
            pressure_some_avg10: 0.0,
        }
    );
}

#[test]
fn in_use_tabs_stay_awake() {
    // A call with no sound (camera, microphone or screen), an upload, text
    // typed since the page loaded, a pinned tab, and an opener or popup of a
    // payment or a sign-in: none sleeps, whatever the reason.
    let p = SleepPolicy::default();
    let kept = [
        TabState {
            capturing: true,
            ..tab(2, 50 * MIN)
        },
        TabState {
            uploading: true,
            ..tab(3, 49 * MIN)
        },
        TabState {
            typed: true,
            ..tab(4, 48 * MIN)
        },
        TabState {
            pinned: true,
            ..tab(5, 47 * MIN)
        },
        TabState {
            paired: true,
            ..tab(6, 46 * MIN)
        },
    ];
    let mut tabs = vec![front(1)];
    tabs.extend(kept.iter().cloned());
    tabs.push(tab(7, 20 * MIN));
    tabs.push(tab(8, MIN));
    // Idle, with room for twelve: only the plain idle tab.
    let big = Memory {
        total_kb: 16 * GIB_KB,
        available_kb: 8 * GIB_KB,
        pressure_some_avg10: 0.0,
    };
    assert_eq!(ids(&p.next(&tabs, &big, NOW)), [7]);
    // Low memory and eight awake: only plain tabs, never the kept ones.
    let pressed = Memory {
        pressure_some_avg10: 50.0,
        ..low()
    };
    let got = ids(&p.next(&tabs, &pressed, NOW));
    assert_eq!(got, [7, 8], "{got:?}");
}

const LIMIT_KB: u64 = 1024 * 1024;

#[test]
fn front_tab_over_the_limit_gets_a_notice_never_a_stop() {
    let t = front(1);
    assert_eq!(memory_use(&t, Some(582 * 1024), LIMIT_KB), MemoryUse::Fine);
    assert_eq!(
        memory_use(&t, Some(LIMIT_KB + 1), LIMIT_KB),
        MemoryUse::Notice
    );
    assert_eq!(
        memory_use(&t, Some(8 * LIMIT_KB), LIMIT_KB),
        MemoryUse::Notice
    );
}

#[test]
fn background_runaway_is_stopped_unless_in_use() {
    let t = tab(2, MIN);
    assert_eq!(memory_use(&t, Some(900 * 1024), LIMIT_KB), MemoryUse::Fine);
    assert_eq!(
        memory_use(&t, Some(LIMIT_KB + 1), LIMIT_KB),
        MemoryUse::Stop
    );
    // Not known yet: nothing is done.
    assert_eq!(memory_use(&t, None, LIMIT_KB), MemoryUse::Fine);
    // Something the person is using is never stopped: a notice instead.
    for in_use in [
        TabState {
            playing: true,
            ..tab(2, MIN)
        },
        TabState {
            capturing: true,
            ..tab(2, MIN)
        },
        TabState {
            uploading: true,
            ..tab(2, MIN)
        },
        TabState {
            typed: true,
            ..tab(2, MIN)
        },
        TabState {
            asks_before_close: true,
            ..tab(2, MIN)
        },
        TabState {
            assistant: true,
            ..tab(2, MIN)
        },
        TabState {
            pinned: true,
            ..tab(2, MIN)
        },
        TabState {
            paired: true,
            ..tab(2, MIN)
        },
    ] {
        assert_eq!(
            memory_use(&in_use, Some(2 * LIMIT_KB), LIMIT_KB),
            MemoryUse::Notice,
            "{in_use:?}"
        );
    }
    // A sleeping tab has no process to stop.
    let asleep = TabState {
        awake: false,
        ..tab(2, MIN)
    };
    assert_eq!(
        memory_use(&asleep, Some(2 * LIMIT_KB), LIMIT_KB),
        MemoryUse::Fine
    );
}

#[test]
fn same_site_is_the_last_two_labels_or_the_whole_address() {
    assert!(same_site(
        "https://mail.example.com/a",
        "https://docs.example.com/b"
    ));
    assert!(same_site(
        "https://example.com/",
        "http://www.example.com:8080/"
    ));
    assert!(!same_site("https://example.com/", "https://example.org/"));
    // An address by number is its own site.
    assert!(same_site(
        "http://127.0.0.30:8765/a",
        "http://127.0.0.30:8765/b"
    ));
    assert!(!same_site(
        "http://127.0.0.30:8765/a",
        "http://127.0.0.31:8765/a"
    ));
    assert!(same_site("http://localhost:1/", "http://localhost:2/"));
    // Pages that are not on the web share with nothing.
    assert!(!same_site("about:blank", "about:blank"));
    assert!(!same_site("", "https://example.com/"));
}
