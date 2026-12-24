//! Card faces: every card (base game and the bundled mods) gets an animated-art
//! motif and a short one-line effect, whatever its file declares.

use ss_sim::cards::{CardAnim, CardPool, parse_cards};

/// Characters that fit on one line of the card face at the small text size.
const LINE: usize = 23;

fn mod_cards() -> CardPool {
    let mut pool = CardPool::builtin();
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../mods");
    let mut files = Vec::new();
    let mut dirs = vec![std::path::PathBuf::from(root)];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x == "ron") && p.parent().is_some_and(|d| d.ends_with("cards")) {
                files.push(p);
            }
        }
    }
    files.sort();
    for f in files {
        let src = std::fs::read_to_string(&f).unwrap();
        pool.extend(parse_cards(&src).unwrap_or_else(|e| panic!("{}: {e}", f.display()))).unwrap();
    }
    pool
}

#[test]
fn every_card_has_art_and_a_short_headline() {
    let pool = mod_cards();
    assert!(pool.cards.len() > 217, "base + mod cards loaded: {}", pool.cards.len());
    let mut used = [0usize; CardAnim::ALL.len()];
    for c in &pool.cards {
        used[c.anim() as usize] += 1;
        let (head, down) = c.headline();
        assert!(!head.is_empty(), "{} has no headline", c.id);
        // Two lines at most on the face (wrapped on words).
        assert!(head.len() <= LINE * 2, "{} headline too long: {head:?}", c.id);
        if let Some(d) = down {
            assert!(!d.is_empty(), "{} empty downside", c.id);
        }
    }
    // The cards spread over many motifs, not one default.
    let distinct = used.iter().filter(|&&n| n > 0).count();
    assert!(distinct >= 16, "only {distinct} motifs in use: {used:?}");
}

#[test]
fn explicit_anim_and_summary_win() {
    let cards = parse_cards(
        r#"(cards: [
        (id: "t:a", name: "A", stats: [Add(Bounces, 1.0)], visuals: (anim: Fire, summary: "Hot bounces")),
        (id: "t:b", name: "B", stats: [Add(Bounces, 1.0)]),
        (id: "t:c", name: "C", category: Chaos),
        (id: "t:d", name: "D", stats: [Mul(Damage, 1.5), Mul(FireRate, 0.8)]),
    ])"#,
    )
    .unwrap();
    assert_eq!(cards[0].anim(), CardAnim::Fire);
    assert_eq!(cards[0].headline().0, "Hot bounces");
    assert_eq!(cards[1].anim(), CardAnim::Ricochet);
    assert_eq!(cards[1].headline().0, "+1 Bounces");
    assert_eq!(cards[2].anim(), CardAnim::Chaos);
    assert_eq!(cards[3].anim(), CardAnim::Impact);
    assert_eq!(cards[3].headline(), ("+50% Damage".to_string(), Some("-20% Fire rate".to_string())));
}
