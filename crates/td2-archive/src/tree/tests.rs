use super::*;
use crate::synthesis;

fn archive() -> Archive {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("synthetic.sdftoc");
    let bytes = synthesis::wrap(b"\x01xA", 32, &[b"a", b"b", b"c", b"d", b"e"]).unwrap();
    std::fs::write(&path, bytes).unwrap();
    Archive::open(&path).unwrap()
}

fn empty() -> Inflated {
    Inflated {
        bytes: vec![0; 16],
        start: 16,
        erased: Vec::new(),
    }
}

fn erase(src: &mut Inflated, at: usize, origin: u16) {
    src.erased.resize(src.erased.len().max(at + 1), 0);
    src.erased[at] = origin;
    src.bytes[at] = 0;
}

fn split(b: &mut Vec<u8>, key: u8) -> usize {
    let at = b.len();
    b.extend_from_slice(&[key, 0, 0, 0, 0]);
    at
}

fn end_left(b: &mut [u8], at: usize) {
    let right = b.len() as u32;
    b[at + 1..at + 5].copy_from_slice(&right.to_le_bytes());
}

fn pair(src: &mut Inflated, key: u8) -> (usize, usize, usize) {
    let b = &mut src.bytes;
    let root = split(b, key);
    b.extend_from_slice(b"\x011B\0\0\0\0");
    let selector = b.len();
    b.extend_from_slice(b"\0\0\x01\0\0\0\0\0\0");
    end_left(b, root);
    let right = b.len();
    b.extend_from_slice(b"\x01bA");
    (root, selector, right)
}

fn suffix(src: &mut Inflated, key: u8) {
    for _ in 0..540 {
        pair(src, key);
    }
    src.bytes.push(0);
}

#[test]
fn trailing_opaque_bytes_never_name_a_file_or_supply_an_ancestor() {
    let archive = archive();
    for tail in [b"\x01xA".as_slice(), b"\x01x"] {
        for hidden in [b"unseen/a", b"unseen/b"] {
            let mut src = empty();
            src.bytes[..hidden.len()].copy_from_slice(hidden);
            src.bytes.extend_from_slice(tail);
            let first = src.bytes.len();
            suffix(&mut src, b'b');
            let report = scan(&archive, &src, |entry| {
                assert!(matches!(entry.path.as_str(), "1" | "b"));
                assert!(!entry.path_complete);
                assert!(entry.locator as usize >= first);
                true
            })
            .unwrap();
            assert_eq!(report.skipped_bytes as usize, first);
            assert_eq!(report.entries, 1080);
            assert!(report.recovered && !report.complete);
        }
    }
}

#[test]
fn only_a_consistent_archive_can_supply_split_key_characters() {
    for key in *b"b_" {
        let archive = archive();
        let mut src = empty();
        for n in 0..540 {
            let (_, selector, right) = pair(&mut src, b'b');
            erase(&mut src, selector, 1);
            erase(&mut src, selector - 2, 2);
            if n == 0 {
                erase(&mut src, right + 1, 3);
            }
        }
        let base = src.bytes.len();
        suffix(&mut src, key);
        let mut inferred = 0;
        let report = scan(&archive, &src, |entry| {
            if !entry.path_inferred.is_empty() {
                inferred += 1;
                assert_eq!(entry.path, "b");
                assert_eq!(entry.path_inferred, [0]);
                assert!(entry.path_gaps.is_empty());
            }
            if entry.descriptor_partial {
                assert!(entry.descriptor_inferred);
                assert_eq!(entry.chunks[0].decoded_size, 1);
            }
            true
        })
        .unwrap();
        if key == b'b' {
            assert_eq!(report.entries, 2160);
            assert_eq!(report.inferred_descriptors, 540);
            assert_eq!(report.partial_descriptors, 540);
            assert_eq!(inferred, 1);
        } else {
            assert_eq!(report.entries, 1080);
            assert_eq!(report.skipped_bytes as usize, base);
            assert_eq!(inferred, 0);
        }
    }
}

#[test]
fn selector_with_two_legal_layouts_has_no_proof() {
    let mut src = empty();
    for _ in 0..3 {
        let root = split(&mut src.bytes, b'b');
        src.bytes.extend_from_slice(b"\x011B\0\0\0\0");
        let at = src.bytes.len();
        // Width zero: empty chunk with offset 8. Width one: header 4
        // followed by a chunk of size 8 at implicit offset 8.
        src.bytes.extend_from_slice(b"\0\x04\0\x08\0\0\0\0\0\0");
        end_left(&mut src.bytes, root);
        src.bytes.extend_from_slice(b"\x01bA");
        erase(&mut src, at, 1);
    }
    let mut proof = Proof::default();
    proof.collect = true;
    proof.prepare(&archive(), &src, src.bytes.len());
    assert_eq!(proof.width(1), None);
}

#[test]
fn a_complete_left_bound_does_not_resolve_an_ambiguous_subtree() {
    let archive = archive();
    let mut src = empty();
    let parent = split(&mut src.bytes, b'z');
    let left = src.bytes.len();
    // Two adjacent segments of one symbol or a single three-symbol
    // segment can both consume these bytes, with the same final leaf.
    src.bytes.extend_from_slice(b"\x01a\x01bA");
    erase(&mut src, left, 1);
    erase(&mut src, left + 2, 2);
    end_left(&mut src.bytes, parent);
    src.bytes.extend_from_slice(b"\x01zA");
    let mut proof = Proof::default();
    proof.collect = true;
    proof.prefix_end = src.bytes.len();
    let mut found = Vec::new();
    let status = walk(
        &archive,
        &src,
        src.start,
        &mut PROBE_WORK.clone(),
        &mut proof,
        |entry| {
            found.push(entry.path);
            true
        },
    )
    .unwrap();
    assert_eq!(found, ["z"]);
    assert_eq!((status.skips, status.skipped), (1, 5));
    assert_eq!(proof.value(1), None);
    assert_eq!(proof.value(2), None);
    assert!(proof.characters.is_empty());
}

#[test]
fn replay_refuses_facts_from_an_earlier_start_swallowed_by_a_skip() {
    let mut src = empty();
    pair(&mut src, b'b');
    let parent = split(&mut src.bytes, b'z');
    let left = src.bytes.len();
    src.bytes.extend_from_slice(b"\x01a\x01b");
    erase(&mut src, left, 1);
    erase(&mut src, left + 2, 2);
    let (inner, _, _) = pair(&mut src, b'b');
    end_left(&mut src.bytes, parent);
    src.bytes.extend_from_slice(b"\x01zA");
    for _ in 0..540 {
        pair(&mut src, b'b');
    }
    let base = src.bytes.len();
    suffix(&mut src, b'b');
    let mut original = Proof::default();
    original.collect = true;
    let archive = archive();
    assert!(replay(&archive, &src, base, &original, &[inner]).is_some());
    assert!(replay(&archive, &src, base, &original, &[src.start]).is_some());
    assert!(replay(&archive, &src, base, &original, &[inner, src.start]).is_none());
}

#[test]
fn an_unknown_field_cannot_hide_a_known_bad_chunk_or_header() {
    let archive = archive();
    for header in [false, true] {
        let mut src = empty();
        let at = src.bytes.len();
        if header {
            src.bytes
                .extend_from_slice(b"B\0\0\0\0\x02\0\x01\0\x01\0\0\0\0\0\0");
            erase(&mut src, at + 6, 1);
        } else {
            src.bytes
                .extend_from_slice(b"C\0\0\0\0\0\x04\x01\x03\0\0\0\0\0\0\0\x01\0\0\0\0\0\0");
            erase(&mut src, at + 17, 1);
        }
        let mut proof = Proof::default();
        let mut budget = PROBE_WORK;
        let mut cur = Cursor::new(&src, at + 1, &mut budget, &mut proof);
        assert!(
            cur.leaf(&archive, src.bytes[at], &PathState::default(), at, false)
                .is_err()
        );
    }
}

#[test]
fn conflicting_history_is_rejected_before_any_callbacks() {
    let mut src = empty();
    for _ in 0..540 {
        pair(&mut src, b'b');
    }
    let (first, _, _) = pair(&mut src, b'b');
    let (second, _, _) = pair(&mut src, b'b');
    erase(&mut src, first + 1, 1);
    erase(&mut src, second + 1, 1);
    erase(&mut src, second + 2, 2);
    let archive = archive();
    assert!(scan(&archive, &src, |_| panic!("inconsistent history escaped")).is_err());
    let mut proof = Proof::default();
    proof.collect = true;
    proof.assign(1, 0).unwrap();
    proof.collect = false;
    assert!(
        walk(
            &archive,
            &src,
            second,
            &mut PROBE_WORK.clone(),
            &mut proof,
            |_| true
        )
        .is_err()
    );
}

#[test]
fn a_late_pointer_cannot_release_an_invalid_earlier_descriptor() {
    let mut src = empty();
    for _ in 0..540 {
        pair(&mut src, b'b');
    }
    let (_, selector, _) = pair(&mut src, b'b');
    // The later pointer supplies an impossible package id for this leaf.
    erase(&mut src, selector + 3, 1);
    let (late, _, _) = pair(&mut src, b'b');
    assert_ne!(src.bytes[late + 1], 0);
    erase(&mut src, late + 1, 1);
    assert!(scan(&archive(), &src, |_| panic!("premature callback")).is_err());
}

fn constrained_tags(conflict: bool) -> (Inflated, usize, usize) {
    let mut src = empty();
    let first = src.bytes.len();
    // Two possible initial segment lengths, one and three.
    src.bytes.extend_from_slice(b"\x01a\x01bA");
    erase(&mut src, first, 1);
    erase(&mut src, first + 2, 2);
    let second = src.bytes.len();
    // The second site permits either {2, 5} or {3, 5}.
    if conflict {
        src.bytes.extend_from_slice(b"\x02ab\x02cdA");
        erase(&mut src, second + 3, 3);
    } else {
        src.bytes.extend_from_slice(b"\x03abc\x01dA");
        erase(&mut src, second + 4, 3);
    }
    erase(&mut src, second, 1);
    (src, first, second)
}

#[test]
fn joint_tag_requires_disjoint_bounds_and_both_witnesses_on_replay() {
    let (src, first, second) = constrained_tags(false);
    let end = src.bytes.len();
    let archive = archive();
    let mut proof = Proof::default();
    proof.collect = true;
    proof.prefix_end = end;
    let mut work = PROBE_WORK;
    assert!(matches!(
        proof.node(&archive, &src, first, second, &mut work),
        Ok(Node::Ambiguous)
    ));
    assert!(matches!(
        proof.node(&archive, &src, first, second, &mut work),
        Ok(Node::Ambiguous)
    ));
    assert_eq!(proof.joint_count(), 0);
    assert!(matches!(
        proof.node(&archive, &src, second, end, &mut work),
        Ok(Node::Segment(3))
    ));
    assert_eq!(proof.value(1), Some(3));
    assert_eq!(proof.joint_count(), 2);
    proof.restart();
    proof.joined = true;
    proof.witness(first, 1, Some(second)).unwrap();
    assert!(!proof.certified());
    assert!(proof.witness(second, 1, Some(end - 1)).is_err());
    assert!(proof.witness(second, 2, Some(end)).is_err());
    assert!(!proof.certified());
    proof.witness(second, 1, Some(end)).unwrap();
    assert!(proof.certified());
}

#[test]
fn an_empty_intersection_or_budget_exhaustion_cannot_supply_a_tag() {
    let archive = archive();
    for conflict in [true, false] {
        let (src, first, second) = constrained_tags(conflict);
        let end = src.bytes.len();
        let mut proof = Proof::default();
        proof.collect = true;
        proof.prefix_end = end;
        let mut work = PROBE_WORK;
        assert!(matches!(
            proof.node(&archive, &src, first, second, &mut work),
            Ok(Node::Ambiguous)
        ));
        if conflict {
            assert!(proof.node(&archive, &src, second, end, &mut work).is_err());
        } else {
            work = 1;
            assert!(matches!(
                proof.node(&archive, &src, second, end, &mut work),
                Ok(Node::Ambiguous)
            ));
            assert_eq!(work, 0);
        }
        assert_eq!(proof.value(1), None);
        assert_eq!(proof.joint_count(), 0);
    }
}

#[test]
fn a_split_crossing_the_anchor_must_end_at_a_verified_suffix_boundary() {
    let archive = archive();
    let mut src = empty();
    let root = split(&mut src.bytes, b'z');
    let (base, _, _) = pair(&mut src, b'b');
    let end = src.bytes.len();
    end_left(&mut src.bytes, root);
    src.bytes.extend_from_slice(b"\x01zA");
    for boundary in [end, end - 1] {
        let mut proof = Proof::default();
        proof.prefix_end = base;
        proof.roots.push(boundary);
        let status = walk(
            &archive,
            &src,
            root,
            &mut PROBE_WORK.clone(),
            &mut proof,
            |_| {
                assert_eq!(boundary, end);
                false
            },
        );
        if boundary == end {
            assert!(status.unwrap().first_closed);
        } else {
            assert!(status.is_err());
        }
    }
}

#[test]
fn symbols_beside_skips_may_veto_a_value_but_never_supply_one() {
    let mut src = empty();
    for _ in 0..2 {
        let (_, selector, _) = pair(&mut src, b'b');
        erase(&mut src, selector, 1);
    }
    let mut proof = Proof::default();
    proof.collect = true;
    proof.prepare(&archive(), &src, src.bytes.len());
    assert_eq!(proof.width(1), Some(0));
    assert!(!proof.compatible_key(1, b'm'));
    assert!(proof.restrict(1, b'm').is_err());
    proof.restrict(1, b'p').unwrap();
    assert_eq!(proof.value(1), None);
    assert!(proof.assign(1, b't').is_err());
    proof.assign(1, b'p').unwrap();
}

#[test]
fn an_incomplete_pointer_requires_all_possible_endpoints_to_agree() {
    let archive = archive();
    for erased_digit in [0, 1] {
        let mut src = empty();
        let field = split(&mut src.bytes, b'z') + 1;
        let at = src.bytes.len();
        src.bytes.extend_from_slice(b"\x03abcA");
        end_left(&mut src.bytes, field - 1);
        let limit = src.bytes.len() + 1;
        src.bytes.extend_from_slice(b"\x01zA");
        erase(&mut src, field + erased_digit, 1);
        erase(&mut src, at, 2);
        let mut proof = Proof::default();
        proof.prefix_end = src.bytes.len();
        proof.collect = true;
        let node = proof
            .bounded_node(&archive, &src, at, field, limit, &mut PROBE_WORK.clone())
            .unwrap();
        if erased_digit == 0 {
            // The child might instead end immediately after an empty leaf.
            assert!(matches!(node, Node::Ambiguous));
            assert_eq!(proof.value(2), None);
        } else {
            assert!(matches!(node, Node::Segment(3)));
            assert_eq!(proof.value(2), Some(3));
        }
    }
}
