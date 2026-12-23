//! 作り物のゲーム画面を本物の Windows OCR と検出器に通す。
#[path = "hud/mod.rs"]
mod hud;
use apexclip::detect::Event;
use hud::*;

#[test]
fn notices_are_found_with_and_without_subtitles() {
    if !ready() {
        return;
    }
    // 字幕あり (780)・字幕なしで下がった位置・通知が 2 つ重なった位置
    for size in SIZES {
        // 2023 年の文面
        let old = Show { notes: vec![("knock_old", 780.)], ..playing() };
        assert_eq!(names(&play(size, &[(playing(), 6), (old, 5)])), [Event::MatchStart, Event::Knock], "{size:?} old");
        for (y, subs) in [(780., vec!["sub1", "sub2"]), (780., vec![]), (850., vec![]), (900., vec![]), (742., vec!["sub1", "sub2", "sub1"])] {
            let on = Show { notes: vec![("knock", y), ("damage", y + 28.)], subs: subs.clone(), ..playing() };
            let v = play(size, &[(playing(), 6), (on, 5), (playing(), 6)]);
            assert_eq!(names(&v), [Event::MatchStart, Event::Knock], "{size:?} y={y} subs={}", subs.len());
        }
        let two = Show { notes: vec![("knock2", 746.), ("kill", 780.)], subs: vec!["sub1", "sub2"], ..playing() };
        let v = play(size, &[(playing(), 6), (two, 5), (playing(), 8)]);
        assert_eq!(names(&v), [Event::MatchStart, Event::Knock, Event::Kill], "{size:?} stacked");
    }
}

#[test]
fn assists_and_subtitles_are_not_kills() {
    if !ready() {
        return;
    }
    for size in SIZES {
        for n in ["assist", "assist_old"] {
            let on = Show { notes: vec![(n, 780.)], subs: vec!["sub1", "sub2"], count: Some((0, 1)), ..playing() };
            assert_eq!(names(&play(size, &[(playing(), 6), (on, 6)])), [Event::MatchStart], "{size:?} {n}");
        }
        // 味方のキルの台詞。折り返した 2 行目には「名前:」がない
        for subs in [vec!["sub5"], vec!["sub3", "sub4"], vec!["sub1", "sub3", "sub4", "sub5"]] {
            for count in [None, Some((0, 1)), Some((2, 0))] {
                let base = Show { count, ..playing() };
                let on = Show { subs: subs.clone(), ..base.clone() };
                let v = play(size, &[(base, 6), (on, 12)]);
                assert_eq!(names(&v), [Event::MatchStart], "{size:?} {subs:?} {count:?}");
            }
        }
    }
}

#[test]
fn a_kill_notice_without_a_new_kill_is_dropped() {
    if !ready() {
        return;
    }
    // 通知と読める文が出ても、右上の自分のキル数が増えなければキルにしない
    for size in SIZES {
        let base = Show { count: Some((2, 1)), ..playing() };
        let on = Show { notes: vec![("kill", 780.)], ..base.clone() };
        assert_eq!(names(&play(size, &[(base.clone(), 6), (on, 6), (base, 10)])), [Event::MatchStart], "{size:?}");
    }
}

#[test]
fn a_missed_notice_is_recovered() {
    if !ready() {
        return;
    }
    for size in SIZES {
        // 右上のキル数だけが増えた
        let after = Show { count: Some((1, 0)), ..playing() };
        let v = play(size, &[(playing(), 14), (after, 10)]);
        assert_eq!(names(&v), [Event::MatchStart, Event::Kill], "{size:?} counter");
        // 通知と数字の両方が見えても 1 回
        let note = Show { notes: vec![("kill", 780.)], ..playing() };
        let both = Show { notes: vec![("kill", 780.)], count: Some((1, 0)), ..playing() };
        let after = Show { count: Some((1, 0)), ..playing() };
        let v = play(size, &[(playing(), 14), (note, 1), (both, 3), (after, 10)]);
        assert_eq!(names(&v), [Event::MatchStart, Event::Kill], "{size:?} both");
        // キルログだけに自分のノックが出た
        let feed = Show { feed: vec![("own", "foe"), ("foe2", "foe3")], ..playing() };
        let v = play(size, &[(playing(), 30), (feed, 12)]);
        assert_eq!(names(&v), [Event::MatchStart, Event::Knock], "{size:?} feed");
    }
}

#[test]
fn a_whole_match_with_a_loss() {
    if !ready() {
        return;
    }
    for size in SIZES {
        let down = Show { bleed: true, count: Some((1, 0)), feed: vec![("foe2", "own")], ..playing() };
        let v = play(
            size,
            &[
                (Show::default(), 6),
                (playing(), 30),
                (Show { notes: vec![("knock", 780.)], subs: vec!["sub2"], ..playing() }, 4),
                (playing(), 6),
                (Show { notes: vec![("kill", 780.)], count: Some((1, 0)), ..playing() }, 4),
                (Show { count: Some((1, 0)), ..playing() }, 20),
                (down, 8),
                (Show { squads: "", ..Default::default() }, 4),
                (Show { wiped: true, ..Default::default() }, 20),
            ],
        );
        let e = names(&v);
        assert_eq!(e[..5], [Event::MatchStart, Event::Knock, Event::Kill, Event::Knocked, Event::Killed], "{size:?}");
        assert_eq!(e[5..], [Event::MatchEnd { placement: Some(20), kills: 1 }], "{size:?}");
    }
}

#[test]
fn a_win() {
    if !ready() {
        return;
    }
    for size in SIZES {
        let v = play(size, &[(playing(), 6), (Show { squads: "squads3", ..playing() }, 10), (Show { champion: true, ..Default::default() }, 8)]);
        assert_eq!(names(&v), [Event::MatchStart, Event::Champion], "{size:?}");
    }
}

#[test]
fn being_moved_to_a_teammate_means_death() {
    if !ready() {
        return;
    }
    for size in SIZES {
        // 観戦に移ると、味方のキル数と名前になる
        let mate = Show { name: "mate", count: Some((4, 2)), ..playing() };
        let v = play(size, &[(playing(), 60), (mate, 14)]);
        assert_eq!(names(&v), [Event::MatchStart, Event::Killed], "{size:?}");
    }
}

/// 1 回の判定にかかる時間。0.5 秒ごとに呼ぶので、これを十分に下回る必要がある。
#[test]
fn timing() {
    if !ready() {
        return;
    }
    let busy = Show {
        notes: vec![("knock", 780.), ("damage", 808.)],
        subs: vec!["sub1", "sub2"],
        count: Some((3, 1)),
        feed: vec![("own", "foe"), ("foe2", "foe3")],
        ..playing()
    };
    for size in SIZES {
        let mut d = Detector::new().unwrap();
        let mut f = draw(size, 1, &busy);
        for i in 0..6 {
            d.step(i as f64 / 2., &mut f).unwrap();
        }
        let t = std::time::Instant::now();
        for i in 6..46 {
            d.step(i as f64 / 2., &mut f).unwrap();
        }
        let ms = t.elapsed().as_secs_f64() * 1e3 / 40.;
        println!("TIMING {size:?} {ms:.1} ms/step");
        assert!(ms < 250., "{ms}");
    }
}
