//! Wrong codes at the staff sign-in that takes the code alone (migration
//! 0027): counted before a code is looked at, per browser, per address and
//! from everywhere together; whoever signs in makes their browser known, under
//! a new id each time; what is listed, lifted and purged.

#[macro_use]
mod common;

use std::num::NonZeroU32;
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use common::*;
use hz_core::staff::passphrase_digest;
use hz_core::{StaffAccountStatus, StaffRole};
use hz_storage::{
    NewStaffAccount, SqlStorage, StaffAccount, StaffAccountUpdate, StaffCodeBan, StaffCodeBanKind,
    StaffCodeLimits, StaffCodeTry, StaffPassphrase, StorageEngine,
};

dual!(
    wrong_codes_ban_a_browser_an_address_and_then_everybody_unknown,
    a_sign_in_makes_its_browser_known,
    a_copy_of_a_browser_is_a_stranger_after_the_next_sign_in,
    a_staff_member_cannot_sign_in_and_guess_in_turns,
    tries_that_arrive_together_are_counted_one_after_the_other,
    bans_are_listed_and_lifted,
    a_shared_browser_charges_whoever_signs_in_next,
    old_wrong_codes_and_browsers_are_purged,
);

fn days(n: i64) -> DateTime<Utc> {
    t0() + Duration::days(n)
}

/// 3 in a row on a browser, 3 from an address, 10 in all, for 30 days.
fn limits(now: DateTime<Utc>) -> StaffCodeLimits {
    StaffCodeLimits {
        device: 3,
        address: 3,
        total: 10,
        since: now - Duration::days(30),
    }
}

fn at(device: &str, address: &str) -> StaffCodeTry {
    StaffCodeTry {
        device_id: format!("device {device}"),
        address_id: format!("address {address}"),
    }
}

async fn account(s: &SqlStorage, login_id: &str) -> StaffAccount {
    let iterations = NonZeroU32::new(1_000).unwrap();
    s.create_staff_account(
        NewStaffAccount {
            login_id: login_id.into(),
            display_name: login_id.into(),
            role: StaffRole::Moderator,
            passphrase: StaffPassphrase {
                digest: passphrase_digest(&[46; 32], login_id, iterations),
                iterations: 1_000,
            },
            enrollment_expires_at: None,
            dev_seeded: false,
        },
        None,
        t0(),
    )
    .await
    .unwrap()
}

/// A wrong code from `who`: `None` when it was let through (and counted).
async fn wrong(s: &SqlStorage, who: &StaffCodeTry, now: DateTime<Utc>) -> Option<StaffCodeBan> {
    let ahead = s.staff_code_ban(who, limits(now)).await.unwrap();
    let begun = s.begin_staff_code_try(who, limits(now), now).await.unwrap();
    assert_eq!(
        ahead,
        begun.as_ref().err().copied(),
        "asking and trying agree"
    );
    begun.err()
}

/// `account` signs in on `who`'s browser, which keeps its id here.
async fn signs_in(s: &SqlStorage, who: &StaffCodeTry, account: &StaffAccount, now: DateTime<Utc>) {
    s.staff_signed_in_on(
        &who.device_id,
        &who.device_id,
        &account.id,
        limits(now),
        now,
    )
    .await
    .unwrap();
}

/// The same with a right code alone.
async fn right(s: &SqlStorage, who: &StaffCodeTry, account: &StaffAccount, now: DateTime<Utc>) {
    let begun = s
        .begin_staff_code_try(who, limits(now), now)
        .await
        .unwrap()
        .expect("not banned");
    s.take_back_staff_code_try(&begun.id).await.unwrap();
    signs_in(s, who, account, now).await;
}

async fn wrong_codes_ban_a_browser_an_address_and_then_everybody_unknown(s: SqlStorage) {
    // One browser that keeps its cookie, on the move.
    for (address, expected) in [
        ("a", None),
        ("b", None),
        ("c", None),
        ("d", Some(StaffCodeBan::Device)),
    ] {
        assert_eq!(wrong(&s, &at("one", address), days(1)).await, expected);
    }
    // An address, with a new browser each time.
    for (device, expected) in [
        ("two", None),
        ("three", None),
        ("four", None),
        ("five", Some(StaffCodeBan::Address)),
    ] {
        assert_eq!(wrong(&s, &at(device, "e"), days(2)).await, expected);
    }
    // Six so far; four more from anywhere, and nobody unknown gets another guess.
    for n in 0..4 {
        assert_eq!(
            wrong(&s, &at(&format!("n{n}"), &format!("n{n}")), days(3)).await,
            None
        );
    }
    let elsewhere = at("fresh", "fresh");
    assert_eq!(
        wrong(&s, &elsewhere, days(4)).await,
        Some(StaffCodeBan::Total)
    );
    // What was refused was not counted: the days alone open it again.
    assert_eq!(
        wrong(&s, &elsewhere, days(30)).await,
        Some(StaffCodeBan::Total)
    );
    assert_eq!(wrong(&s, &elsewhere, days(31)).await, None);
    assert_eq!(wrong(&s, &at("one", "a"), days(31)).await, None);
    assert_eq!(
        wrong(&s, &at("six", "e"), days(31)).await,
        Some(StaffCodeBan::Address)
    );
    assert_eq!(wrong(&s, &at("six", "e"), days(32)).await, None);
}

async fn a_sign_in_makes_its_browser_known(s: SqlStorage) {
    let mira = account(&s, "mira").await;
    let desk = at("desk", "centre");
    let here = |since: i64| s.staff_browser_account("device desk", days(since));
    assert_eq!(here(0).await.unwrap(), None);
    // Mistyped twice, then right: the two are hers, not the centre's.
    for _ in 0..2 {
        assert_eq!(wrong(&s, &desk, days(1)).await, None);
    }
    right(&s, &desk, &mira, days(1)).await;
    assert_eq!(
        s.list_staff_code_bans(limits(days(1))).await.unwrap().wrong,
        0
    );
    assert_eq!(here(0).await.unwrap(), Some(mira.id.clone()));
    assert_eq!(here(1).await.unwrap(), None);
    // Her browser starts again from nothing, wherever it is.
    for expected in [None, None, None, Some(StaffCodeBan::Device)] {
        assert_eq!(wrong(&s, &at("desk", "train"), days(2)).await, expected);
    }
    // The three words end that: the next sign-in on it. Nothing is left in the
    // list, whatever id the browser has from then on.
    let listed = || async {
        s.list_staff_code_bans(limits(days(2)))
            .await
            .unwrap()
            .entries
    };
    assert_eq!(listed().await.len(), 1);
    signs_in(&s, &desk, &mira, days(2)).await;
    assert_eq!(listed().await, []);
    assert_eq!(wrong(&s, &desk, days(3)).await, None);
    right(&s, &desk, &mira, days(3)).await;

    // Strangers use up what everybody unknown has, three of them right there.
    for n in 0..10 {
        let address = if n < 3 {
            "centre".to_owned()
        } else {
            format!("s{n}")
        };
        assert_eq!(
            wrong(&s, &at(&format!("s{n}"), &address), days(4)).await,
            None
        );
    }
    let elsewhere = at("fresh", "fresh");
    assert_eq!(
        wrong(&s, &elsewhere, days(4)).await,
        Some(StaffCodeBan::Total)
    );
    // Her browser does not notice, neither there nor on the way.
    right(&s, &desk, &mira, days(4)).await;
    right(&s, &at("desk", "hotel"), &mira, days(4)).await;
    // A new browser at the centre does.
    assert_eq!(
        wrong(&s, &at("new", "centre"), days(4)).await,
        Some(StaffCodeBan::Address)
    );

    // A browser whose account was disabled is unknown again.
    let ned = account(&s, "ned").await;
    signs_in(&s, &at("ned", "ned"), &ned, days(4)).await;
    assert_eq!(wrong(&s, &at("ned", "away"), days(5)).await, None);
    let off = StaffAccountUpdate {
        status: Some(StaffAccountStatus::Disabled),
        ..StaffAccountUpdate::default()
    };
    s.update_staff_account(&ned.id, off, None, days(5))
        .await
        .unwrap();
    assert_eq!(
        wrong(&s, &at("ned", "away"), days(5)).await,
        Some(StaffCodeBan::Total)
    );
}

async fn a_copy_of_a_browser_is_a_stranger_after_the_next_sign_in(s: SqlStorage) {
    let (mira, ned) = (account(&s, "mira").await, account(&s, "ned").await);
    let on = |from: &'static str, to: &'static str, who: &StaffAccount, at: i64| {
        let (s, id) = (&s, who.id.clone());
        async move {
            s.staff_signed_in_on(from, to, &id, limits(days(at)), days(at))
                .await
                .unwrap();
        }
    };
    // Two people share a desk; every sign-in gives its browser a new id.
    on("device 0", "device 1", &mira, 1).await;
    on("device 1", "device 2", &ned, 2).await;
    // The answer with the new id may get lost: the old one goes minutes later.
    let old = |now: DateTime<Utc>| s.staff_browser_account("device 1", limits(now).since);
    let later = days(2) + Duration::minutes(9);
    assert_eq!(old(later).await.unwrap(), Some(ned.id.clone()));
    let later = days(2) + Duration::minutes(10);
    assert_eq!(old(later).await.unwrap(), None);
    let begun = s
        .begin_staff_code_try(&at("2", "centre"), limits(days(3)), days(3))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        begun.accounts,
        [ned.id.clone(), mira.id.clone()],
        "both, the last one first"
    );
    // Whoever copied what it kept before is nobody, and counts as such.
    assert_eq!(wrong(&s, &at("1", "elsewhere"), days(3)).await, None);
    assert_eq!(
        s.list_staff_code_bans(limits(days(3))).await.unwrap().wrong,
        1
    );
}

async fn a_staff_member_cannot_sign_in_and_guess_in_turns(s: SqlStorage) {
    let mallory = account(&s, "mallory").await;
    let mut guesses = 0;
    // Two guesses, their own code, two guesses ... on browsers of all kinds
    // and from more and more addresses.
    for turn in 0..60 {
        let device = if turn % 2 == 0 {
            "same".to_owned()
        } else {
            format!("new {turn}")
        };
        let who = at(&device, &format!("address {}", turn / 3));
        for _ in 0..2 {
            if wrong(&s, &who, days(1)).await.is_none() {
                guesses += 1;
            }
        }
        signs_in(&s, &who, &mallory, days(1)).await;
    }
    // Ten of their own, and ten that are nobody's.
    assert_eq!(guesses, 20);
    let bans = s.list_staff_code_bans(limits(days(1))).await.unwrap();
    assert!(
        bans.entries
            .iter()
            .any(|b| b.kind == StaffCodeBanKind::Account && b.id == mallory.id && b.wrong == 10),
        "{bans:?}"
    );
}

async fn tries_that_arrive_together_are_counted_one_after_the_other(s: SqlStorage) {
    let s = Arc::new(s);
    let tries = (0..40).map(|n| {
        let s = s.clone();
        tokio::spawn(async move {
            let who = at(&format!("d{n}"), "one address");
            s.begin_staff_code_try(&who, limits(days(1)), days(1))
                .await
                .unwrap()
                .is_ok()
        })
    });
    let mut let_through = 0;
    for a_try in tries.collect::<Vec<_>>() {
        let_through += usize::from(a_try.await.unwrap());
    }
    assert_eq!(let_through, 3, "as many as one address may");
}

async fn bans_are_listed_and_lifted(s: SqlStorage) {
    let now = days(1);
    for device in ["one", "two", "three"] {
        assert_eq!(wrong(&s, &at(device, "x"), now).await, None);
    }
    for address in ["p", "q", "r"] {
        assert_eq!(wrong(&s, &at("moving", address), days(2)).await, None);
    }
    let list = || async {
        let bans = s.list_staff_code_bans(limits(days(2))).await.unwrap();
        let entries: Vec<_> = bans
            .entries
            .iter()
            .map(|b| (b.kind, b.id.clone(), b.wrong, b.last_at))
            .collect();
        (bans.wrong, entries)
    };
    use StaffCodeBanKind::{Address, Device};
    assert_eq!(
        list().await,
        (
            6,
            vec![
                (Address, "address x".to_owned(), 3, now),
                (Device, "device moving".to_owned(), 3, days(2)),
            ]
        )
    );
    // Lifted: they may try again, but nobody gets more guesses by it.
    assert_eq!(
        s.lift_staff_code_ban(Address, "address y").await.unwrap(),
        0
    );
    assert_eq!(
        s.lift_staff_code_ban(Address, "address x").await.unwrap(),
        3
    );
    assert_eq!(wrong(&s, &at("four", "x"), days(2)).await, None);
    assert_eq!(
        s.lift_staff_code_ban(Device, "device moving")
            .await
            .unwrap(),
        3
    );
    assert_eq!(list().await, (7, vec![]));
    for n in 0..3 {
        assert_eq!(
            wrong(&s, &at(&format!("z{n}"), &format!("z{n}")), days(2)).await,
            None
        );
    }
    assert_eq!(
        wrong(&s, &at("moving", "x"), days(2)).await,
        Some(StaffCodeBan::Total)
    );
    // One person who mistyped is listed as a browser and as an address:
    // lifting either frees both. (A month later: nothing is left of the above.)
    let then = days(40);
    let who = at("home", "home");
    for (kind, id) in [(Device, "device home"), (Address, "address home")] {
        for _ in 0..3 {
            assert_eq!(wrong(&s, &who, then).await, None);
        }
        let bans = || s.list_staff_code_bans(limits(then));
        assert_eq!(bans().await.unwrap().entries.len(), 2);
        assert_eq!(s.lift_staff_code_ban(kind, id).await.unwrap(), 3);
        assert_eq!(bans().await.unwrap().entries, []);
    }
    let left = s.list_staff_code_bans(limits(then)).await.unwrap();
    assert_eq!(left.wrong, 6, "nobody gets more guesses by it");
}

/// Wrong codes each account is charged with now.
async fn charged(s: &SqlStorage, who: &StaffAccount, now: DateTime<Utc>) -> i64 {
    let every_one = StaffCodeLimits {
        device: 1_000,
        address: 1_000,
        total: 1,
        since: limits(now).since,
    };
    let bans = s.list_staff_code_bans(every_one).await.unwrap();
    let theirs = bans.entries.iter().find(|ban| ban.id == who.id);
    theirs.map_or(0, |ban| ban.wrong)
}

async fn a_shared_browser_charges_whoever_signs_in_next(s: SqlStorage) {
    let (ann, ben) = (account(&s, "ann").await, account(&s, "ben").await);
    let desk = at("desk", "centre");
    signs_in(&s, &desk, &ann, days(1)).await;
    // Ben mistypes where Ann was last, and then signs in.
    let later = days(1) + Duration::hours(1);
    for _ in 0..2 {
        assert_eq!(wrong(&s, &desk, later).await, None);
    }
    signs_in(&s, &desk, &ben, later).await;
    assert_eq!(charged(&s, &ann, later).await, 0);
    assert_eq!(charged(&s, &ben, later).await, 2);

    // Ben guesses in turns with Ann's sign-ins. Once he has used up his own,
    // what he does there is held against her browsers too, and that ends it.
    let mut guesses = 2;
    for turn in 0..40 {
        // A laptop that moves: an address alone would stop him earlier.
        let desk = at("desk", &format!("network {turn}"));
        let (hers, his) = (Duration::hours(2 * turn), Duration::hours(2 * turn + 1));
        signs_in(&s, &desk, &ann, days(2) + hers).await;
        for _ in 0..2 {
            let refused = wrong(&s, &desk, days(2) + his).await;
            guesses += i32::from(refused.is_none());
        }
        signs_in(&s, &desk, &ben, days(2) + his).await;
    }
    let now = days(6);
    assert_eq!(charged(&s, &ben, now).await, 10);
    assert_eq!(charged(&s, &ann, now).await, 10);
    assert_eq!(guesses, 30, "his, hers and everybody's");

    // Another admin lets Ann start again; what Ben has stays.
    let lifted = s.lift_staff_code_ban(StaffCodeBanKind::Account, &ann.id);
    assert_eq!(lifted.await.unwrap(), 10);
    assert_eq!(charged(&s, &ann, now).await, 0);
    assert_eq!(charged(&s, &ben, now).await, 10);
    signs_in(&s, &at("ann", "home"), &ann, now).await;
    assert_eq!(wrong(&s, &at("ann", "home"), now).await, None);
}

async fn old_wrong_codes_and_browsers_are_purged(s: SqlStorage) {
    let mira = account(&s, "mira").await;
    assert_eq!(wrong(&s, &at("a", "a"), days(1)).await, None);
    assert_eq!(wrong(&s, &at("b", "b"), days(5)).await, None);
    right(&s, &at("old", "old"), &mira, days(1)).await;
    right(&s, &at("new", "new"), &mira, days(5)).await;
    assert_eq!(s.purge_staff_wrong_codes(days(1)).await.unwrap(), 2);
    assert_eq!(s.purge_staff_wrong_codes(days(1)).await.unwrap(), 0);
    assert_eq!(s.purge_staff_wrong_codes(days(5)).await.unwrap(), 2);
}
