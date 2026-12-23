//! 作り物のゲーム画面を本物の Windows OCR と検出器に通す。
#[path = "hud/mod.rs"]
mod hud;
use apexclip::detect::{Detector, Event};
use hud::*;

#[test]
fn counters_alone_find_knocks_and_kills() {
    if !ready() {
        return;
    }
    // 通知がまったく読めなくても、右上の数字だけで拾える
    for size in SIZES {
        let at = |kills, assists, knocks| Show { count: (kills, assists), knocks, ..playing() };
        let v = play(size, &[(playing(), 14), (at(0, 0, 1), 8), (at(1, 0, 1), 8), (at(1, 1, 1), 8), (at(1, 1, 3), 8), (at(2, 1, 3), 8)]);
        let want = [(7., Event::Knock), (11., Event::Kill), (19., Event::Knock), (23., Event::Kill)];
        assert_eq!(v[1..], want, "{size:?}");
    }
}

#[test]
fn notices_are_found_with_and_without_subtitles() {
    if !ready() {
        return;
    }
    for size in SIZES {
        let base = Show { squads: 20, ..playing() };
        // 2023 年の文面 / 字幕あり (780)・字幕なしで下がった位置・通知が 2 つ重なった位置
        let mut cases = vec![(vec![("knock_old", 780.)], vec![])];
        for (y, subs) in [(780., vec!["sub1", "sub2"]), (780., vec![]), (850., vec![]), (900., vec![]), (742., vec!["sub1", "sub2", "sub1"])] {
            cases.push((vec![("knock", y), ("damage", y + 28.)], subs));
        }
        for (notes, subs) in cases {
            // 通知が出てから 1 秒後に数字が増える。通知を読めていれば、時刻は通知のほうになる
            let on = Show { notes: notes.clone(), subs: subs.clone(), ..base.clone() };
            let up = Show { knocks: 1, ..on.clone() };
            let v = play(size, &[(base.clone(), 14), (on, 2), (up, 3), (Show { knocks: 1, ..base.clone() }, 8)]);
            assert_eq!(names(&v), [Event::MatchStart, Event::Knock], "{size:?} {notes:?} {subs:?}");
            assert!((v[1].0 - 7.).abs() < 0.6, "{size:?} {notes:?} {subs:?} {}", v[1].0);
        }
    }
}

#[test]
fn assists_and_subtitles_are_not_events() {
    if !ready() {
        return;
    }
    for size in SIZES {
        for n in ["assist", "assist_old"] {
            let after = Show { count: (0, 1), ..playing() };
            let on = Show { notes: vec![(n, 780.)], subs: vec!["sub1", "sub2"], ..after.clone() };
            assert_eq!(names(&play(size, &[(playing(), 14), (on, 6), (after, 14)])), [Event::MatchStart], "{size:?} {n}");
        }
        // 味方のキルの台詞。折り返した 2 行目には「名前:」がない
        for subs in [vec!["sub5"], vec!["sub3", "sub4"], vec!["sub1", "sub3", "sub4", "sub5"]] {
            for count in [(0, 0), (0, 1), (2, 0)] {
                let base = Show { count, ..playing() };
                let on = Show { subs: subs.clone(), ..base.clone() };
                let v = play(size, &[(base.clone(), 6), (on, 12), (base, 14)]);
                assert_eq!(names(&v), [Event::MatchStart], "{size:?} {subs:?} {count:?}");
            }
        }
    }
}

#[test]
fn a_notice_without_a_new_count_is_dropped() {
    if !ready() {
        return;
    }
    // 通知と読める文が出ても、右上の自分の数が増えなければイベントにしない
    for size in SIZES {
        for (count, knocks) in [((0, 0), 0), ((2, 1), 1)] {
            for n in ["kill", "knock"] {
                let base = Show { count, knocks, ..playing() };
                let on = Show { notes: vec![(n, 780.)], ..base.clone() };
                assert_eq!(names(&play(size, &[(base.clone(), 14), (on, 6), (base, 14)])), [Event::MatchStart], "{size:?} {n} {count:?}");
            }
        }
    }
}

#[test]
fn a_whole_match_with_a_loss() {
    if !ready() {
        return;
    }
    for size in SIZES {
        let down = Show { bleed: true, count: (1, 0), knocks: 1, feed: vec![("foe2", "own")], ..playing() };
        let v = play(
            size,
            &[
                (Show::default(), 6),
                (playing(), 30),
                (Show { notes: vec![("knock", 780.)], subs: vec!["sub2"], knocks: 1, ..playing() }, 4),
                (Show { knocks: 1, ..playing() }, 6),
                (Show { notes: vec![("kill", 780.)], count: (1, 0), knocks: 1, ..playing() }, 4),
                (Show { squads: 4, count: (1, 0), knocks: 1, ..playing() }, 20),
                (Show { squads: 4, ..down }, 8),
                (Show::default(), 4),
                (Show { result: Some((157., "wiped", Some(4))), ..Default::default() }, 24),
            ],
        );
        let e = names(&v);
        assert_eq!(e[..5], [Event::MatchStart, Event::Knock, Event::Kill, Event::Knocked, Event::Killed], "{size:?}");
        assert_eq!(e[5..], [Event::MatchEnd { placement: Some(4), kills: 1 }], "{size:?}");
    }
}

#[test]
fn placement_does_not_need_the_result_screen() {
    if !ready() {
        return;
    }
    let left = |n: u32| Show { squads: n, ..playing() };
    let gone = Show::default;
    for size in SIZES {
        // 倒されてすぐロビーへ戻り、結果画面が一度も映らない
        let down = Show { bleed: true, ..left(4) };
        let v = play(size, &[(playing(), 8), (left(4), 20), (down, 8), (gone(), 40)]);
        let end = v.last().unwrap();
        assert_eq!(end.1, Event::MatchEnd { placement: Some(4), kills: 0 }, "{size:?} {v:?}");
        // 時刻は HUD が消えたとき (18 秒) に戻る
        assert!((17.0..19.0).contains(&end.0), "{size:?} {}", end.0);
        // 結果画面の順位が読めたら、そちらを採る。帯の位置は 2 通り、順位は見出しより遅れて出る
        for y in [157., 192.] {
            let res = |r| Show { result: Some((y, "wiped", r)), ..gone() };
            let down = Show { bleed: true, ..left(5) };
            let v = play(size, &[(playing(), 8), (left(5), 12), (down, 8), (gone(), 6), (res(None), 6), (res(Some(4)), 16)]);
            let end = v.last().unwrap();
            assert_eq!(end.1, Event::MatchEnd { placement: Some(4), kills: 0 }, "{size:?} y={y} {v:?}");
        }
    }
}

#[test]
fn a_hidden_hud_does_not_end_the_match() {
    if !ready() {
        return;
    }
    // 生きているときにマップを 25 秒開いていても、試合は続いている
    for size in SIZES {
        let v = play(size, &[(playing(), 10), (Show::default(), 50), (playing(), 10)]);
        assert_eq!(names(&v), [Event::MatchStart], "{size:?}");
    }
}

#[test]
fn a_match_starts_at_the_drop() {
    if !ready() {
        return;
    }
    let sky = |s: Show| Show { sky: true, name: "name", ..s };
    let ship = sky(Show { drop: vec![("aboard", 378.), ("jumpmaster", 857.)], ..Default::default() });
    let dive = |squads: u32| sky(Show { squads, drop: vec![("follow", 857.), ("unfollow", 900.)], ..Default::default() });
    let ban = Show { drop: vec![("banphase", 700.)], ..Default::default() };
    for size in SIZES {
        // 降下船で 20 秒。残り部隊数は自分が飛んだ 30 秒の時点で出る
        let v = play(size, &[(Show::default(), 20), (ship.clone(), 40), (dive(19), 20), (playing(), 6)]);
        assert_eq!(names(&v), [Event::MatchStart], "{size:?} ship");
        assert!((28.0..32.5).contains(&v[0].0), "{size:?} ship {}", v[0].0);
        // 降下船の表示がない流れ (BAN のあと、決められた場所へ降下)
        let v = play(size, &[(ban.clone(), 40), (sky(Show { squads: 20, ..Default::default() }), 20), (playing(), 6)]);
        assert_eq!(names(&v), [Event::MatchStart], "{size:?} zone");
        assert!((19.5..25.0).contains(&v[0].0), "{size:?} zone {}", v[0].0);
        // 降下の前に解散した
        let v = play(size, &[(ban.clone(), 20), (ship.clone(), 10), (Show::default(), 40)]);
        assert!(v.is_empty(), "{size:?} {v:?}");
    }
}

#[test]
fn a_win() {
    if !ready() {
        return;
    }
    for size in SIZES {
        for big in [true, false] {
            let last = Show { squads: 3, ..playing() };
            let won = Show { champion: Some(big), ..Default::default() };
            let res = Show { result: Some((192., "won", Some(1))), ..Default::default() };
            let v = play(size, &[(playing(), 6), (last, 10), (won, 8), (Show::default(), 20), (res, 24)]);
            assert_eq!(names(&v), [Event::MatchStart, Event::Champion, Event::MatchEnd { placement: Some(1), kills: 0 }], "{size:?} {big}");
        }
    }
}

#[test]
fn being_moved_to_a_teammate_means_death() {
    if !ready() {
        return;
    }
    for size in SIZES {
        // 観戦に移ると、味方のキル数と名前になる
        let mate = Show { name: "mate", count: (4, 2), ..playing() };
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
        count: (3, 1), knocks: 4,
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
