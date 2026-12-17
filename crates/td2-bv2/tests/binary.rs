use td2_bv2::{BvError, Format, Value, parse};

// Small synthetic fixtures only. All offsets, tags, names and payloads are
// supplied by the test and are independent of any resource archive.
fn number(bytes: &mut Vec<u8>, n: u32, bvm: bool) {
    let (width, extra) = match n {
        0..=63 => (0, 0),
        64..=16_383 => (1, 1),
        16_384..=0x3fff_ffff => (2, 3),
        _ => (3, 4),
    };
    packed(bytes, n, bvm, width, extra)
}

fn word(bytes: &mut Vec<u8>, n: u32, bvm: bool) {
    let (width, extra) = match n as i32 {
        -32..=31 => (0, 0),
        -8192..=8191 => (1, 1),
        -536_870_912..=536_870_911 => (2, 3),
        _ => (3, 4),
    };
    packed(bytes, n, bvm, width, extra)
}

fn packed(bytes: &mut Vec<u8>, n: u32, bvm: bool, width: u8, extra: usize) {
    let bits = if width == 3 { 0 } else { n as u8 & 63 };
    bytes.push(if bvm {
        (width << 6) | bits
    } else {
        (bits << 2) | width
    });
    let tail = if width == 3 { n } else { n >> 6 };
    bytes.extend_from_slice(&tail.to_le_bytes()[..extra]);
}

fn fixture(bvm: bool, strings: &[(&str, bool)], words: &[u32], tags: &[u32], root: u32) -> Vec<u8> {
    let mut bytes = if bvm {
        b"\xffBVM".to_vec()
    } else {
        b"\xffBV2".to_vec()
    };
    let flagged = tags.iter().map(|tag| tag & 1).sum();
    for n in [
        4,
        strings.len() as u32,
        tags.len() as u32,
        flagged,
        words.len() as u32,
    ] {
        number(&mut bytes, n, bvm);
    }
    word(&mut bytes, root, bvm);
    for &(s, flag) in strings {
        number(&mut bytes, s.len() as u32 * 2 + u32::from(flag), bvm);
    }
    for &(s, _) in strings {
        bytes.extend_from_slice(s.as_bytes());
        bytes.push(0);
    }
    for &n in words {
        word(&mut bytes, n, bvm);
    }
    for &n in tags {
        number(&mut bytes, n, bvm);
    }
    bytes
}

fn slot(n: u32) -> u32 {
    15 + 4 * n
}

#[test]
fn compact_widths_and_scalar_encodings() {
    for bvm in [false, true] {
        let words = [
            11,
            0,
            3,
            7,
            11,
            0,
            88,
            80_000,
            0xffff_fff8,
            0x3733_3335,
            0x3c00_0001,
            0xbf00_0001,
            0x4080_0001,
        ];
        let bytes = fixture(bvm, &[], &words, &[0], slot(0));
        let doc = parse(&bytes).unwrap();
        assert_eq!(doc.format, if bvm { Format::Bvm } else { Format::Bv2 });
        assert_eq!(
            doc.root.as_table().unwrap().items,
            [
                Value::Null,
                Value::Bool(true),
                Value::Bool(false),
                Value::Integer(0),
                Value::Integer(22),
                Value::Integer(20_000),
                Value::Integer(-2),
                Value::Float(f64::from(0.1f32)),
                Value::Float(0.5),
                Value::Float(-1.5),
                Value::Float(2.5),
            ]
        );
        let raw = doc.binary.unwrap();
        assert_eq!(raw.words, words);
        assert_eq!(raw.tags, [0]);
        assert_eq!(raw.version, 4);
    }
}

#[test]
fn id_keys_vectors_and_preserved_words() {
    let mut words = vec![
        0x8000_0000,
        0x89ab_cdef,
        0x0123_4567,
        0x0123_4567,
        0x89ab_cdef,
        0x7654_3210,
        0xfedc_ba98,
        1,
        2,
        3,
        4,
    ];
    let tags = [2, 4, 23, 24, 10, 12, 14, 16, 18, 20, 0];
    for len in [4, 3, 2] {
        words.extend_from_slice(&[0.5f32.to_bits(), (-2.25f32).to_bits(), 0, 0][..len]);
        words.extend_from_slice(&[u32::MAX, 1, 2, 3][..len]);
    }
    words.extend_from_slice(&[8, 1, slot(0), slot(1)]);
    words.extend((4..10).map(slot));
    words.extend_from_slice(&[slot(2), slot(3)]);
    let doc = parse(&fixture(false, &[], &words, &tags, slot(10))).unwrap();
    let items = &doc.root.as_table().unwrap().items;
    assert_eq!(items[0], Value::Bits32("80000000".into()));
    assert_eq!(items[1], Value::Bits64("0123456789ABCDEF".into()));
    assert_eq!(items[2], Value::FloatVector(vec![0.5, -2.25, 0.0, 0.0]));
    assert_eq!(items[3], Value::IntegerVector(vec![-1, 1, 2, 3]));
    assert_eq!(items[4], Value::FloatVector(vec![0.5, -2.25, 0.0]));
    assert_eq!(items[5], Value::IntegerVector(vec![-1, 1, 2]));
    assert_eq!(items[6], Value::FloatVector(vec![0.5, -2.25]));
    assert_eq!(items[7], Value::IntegerVector(vec![-1, 1]));
    assert_eq!(
        doc.resource_ids(),
        [
            "89ABCDEF01234567FEDCBA9876543210",
            "00000002000000010000000400000003"
        ]
    );
    assert_eq!(doc.binary.as_ref().unwrap().flagged_slots, 1);
    let json = serde_json::to_value(&doc).unwrap();
    assert_eq!(json["root"]["value"]["fields"][0]["value"]["type"], "uid24");
    assert_eq!(
        json["binary"]["words"].as_array().unwrap().len(),
        words.len()
    );
    let mut text = Vec::new();
    doc.write_text(&mut text).unwrap();
    let text = String::from_utf8(text).unwrap();
    assert!(text.contains("int3[-1, 1, 2]"));
    assert!(text.contains("#89ABCDEF01234567FEDCBA9876543210 = uid24("));
}

fn material() -> Vec<u8> {
    let strings = [
        ("textures", true),
        ("name", true),
        ("value", true),
        ("Color", false),
        ("a/test.dds", false),
        ("", false),
        ("Parent", true),
        ("base.mmaterial", false),
        ("unused", false),
    ];
    let words = [
        0,
        2,
        10,
        18,
        26,
        38,
        0,
        2,
        10,
        18,
        26,
        46,
        3,
        0,
        slot(0),
        slot(1),
        slot(0),
        0,
        2,
        2,
        50,
        slot(2),
        58,
    ];
    fixture(false, &strings, &words, &[0, 0, 0, 0], slot(3))
}

#[test]
fn material_uses_keys_then_values_and_keeps_repeated_slots() {
    let doc = parse(&material()).unwrap();
    assert!(doc.is_material());
    assert_eq!(doc.parent_material(), Some("base.mmaterial"));
    let slots = doc.checked_texture_slots().unwrap();
    assert_eq!(slots, doc.texture_slots());
    assert_eq!(slots.len(), 3);
    assert_eq!(slots[0].slot, "Color");
    assert_eq!(slots[0].path, "a/test.dds");
    assert!(slots[1].path.is_empty());
    assert_eq!(slots[0], slots[2]);
    assert_eq!(
        doc.resource_paths(),
        ["a/test.dds", "a/test.dds", "base.mmaterial"]
    );
    let mut text = Vec::new();
    doc.write_text(&mut text).unwrap();
    let text = String::from_utf8(text).unwrap();
    assert!(text.starts_with("BV2 v4\n{\n  textures = {\n    [0] = {"));
    assert_eq!(text.matches("value = file \"a/test.dds\"").count(), 2);
    let raw = doc.binary.unwrap();
    assert!(raw.strings[0].flagged);
    assert_eq!(raw.strings[8].text, "unused");
}

#[test]
fn rejects_every_truncated_prefix_and_trailing_data() {
    let mut data = material();
    for n in 0..data.len() {
        assert_eq!(
            parse(&data[..n]).unwrap_err().code(),
            "bv2_truncated",
            "{n}"
        );
    }
    data.push(0);
    assert_eq!(parse(&data).unwrap_err().code(), "bv2_invalid");
}

#[test]
fn rejects_unsupported_or_invalid_encodings_even_in_unused_slots() {
    let raw = |words: &[u32], tags: &[u32], root| fixture(false, &[], words, tags, root);
    assert_eq!(parse(b"\xffXYZ").unwrap_err().code(), "bv2_unsupported");
    assert_eq!(parse(b"\xffBV2\x14").unwrap_err().code(), "bv2_unsupported");
    assert!(matches!(
        parse(&raw(&[], &[26], 0)),
        Err(BvError::Slot { tag: 26, .. })
    ));
    for input in [
        raw(&[], &[], 2),                        // no string table
        raw(&[], &[], slot(0)),                  // no slot table
        raw(&[1, 0, slot(0)], &[0], 3),          // self-reference
        raw(&[1, 0, slot(1), 0, 0], &[0, 0], 3), // forward reference
        raw(&[1, 0, 6], &[0], 3),                // invalid file string
        raw(&[u32::MAX, u32::MAX], &[0], 3),
        raw(&[0], &[0], 3),
        raw(&[0, 0], &[12], 3),
        raw(&[0, 0, 0], &[0], 3),
        raw(&[0, f32::INFINITY.to_bits()], &[18], 3),
        raw(&[f32::NAN.to_bits(), 0, 0], &[14], slot(0)),
        b"\xffBV2\x07\x04\x00\x00\x00".to_vec(),
    ] {
        assert_eq!(parse(&input).unwrap_err().code(), "bv2_invalid");
    }
    let mut flagged = raw(&[0, 0], &[1], 3);
    flagged[7] = 0;
    assert_eq!(parse(&flagged).unwrap_err().code(), "bv2_invalid");
    let mut s = fixture(false, &[("x", false)], &[], &[], 2);
    s[11] = 0xff;
    assert_eq!(parse(&s).unwrap_err().code(), "bv2_invalid");
    s[11] = b'x';
    s[12] = b'y';
    assert_eq!(parse(&s).unwrap_err().code(), "bv2_invalid");
}

#[test]
fn caps_depth_table_counts_and_reference_expansion() {
    let chain = |depth, copies| {
        let mut words = vec![0, 0];
        for i in 0..depth {
            words.extend([copies, 0]);
            words.extend(std::iter::repeat_n(slot(i), copies as usize));
        }
        fixture(
            false,
            &[],
            &words,
            &vec![0; depth as usize + 1],
            slot(depth),
        )
    };
    assert!(parse(&chain(28, 1)).is_ok());
    assert_eq!(parse(&chain(29, 1)).unwrap_err().code(), "bv2_limit");
    assert_eq!(parse(&chain(17, 2)).unwrap_err().code(), "bv2_limit");
    let mut giant = b"\xffBV2\x10".to_vec();
    number(&mut giant, u32::MAX, false);
    assert_eq!(parse(&giant).unwrap_err().code(), "bv2_limit");
    let mut words = vec![33, 0];
    words.extend([2; 33]);
    let long = "x".repeat(1024 * 1024);
    let repeated = fixture(false, &[(&long, false)], &words, &[0], slot(0));
    assert_eq!(parse(&repeated).unwrap_err().code(), "bv2_limit");
}

#[test]
fn sign_extend_before_interpreting_vectors_root_and_identifiers() {
    // Literal wire bytes exercise the boundaries independently of the encoder.
    let bytes = b"\xffBV2\x10\x00\x04\x00\x10\x3c\xfc\x71\xfe\x36\x8e\x00\x00\x51\xff\x30";
    let doc = parse(bytes).unwrap();
    assert_eq!(doc.root, Value::IntegerVector(vec![-1, -100, 9101, -44]));
    let raw = doc.binary.unwrap();
    assert_eq!(raw.word_widths, [6, 14, 30, 14]);
    assert_eq!(raw.root_width, 6);
    let negative = parse(b"\xffBV2\x10\x00\x00\x00\x00\xf0").unwrap();
    assert_eq!(negative.root, Value::Integer(-1));
    let id = fixture(
        false,
        &[],
        &[0xf122_3344, 0x5544_3322, 0xffff_ffee, 0xffff_ff00],
        &[22],
        slot(0),
    );
    let doc = parse(&id).unwrap();
    assert_eq!(doc.resource_ids(), ["55443322F1223344FFFFFF00FFFFFFEE"]);
    assert_eq!(doc.binary.unwrap().word_widths, [30, 32, 6, 14]);
}

#[test]
fn sparse_numeric_keys_do_not_fill_or_reindex_null_items() {
    let bytes = fixture(
        false,
        &[("entry", false)],
        &[4, 2, 3, 3, 2, 2, 416, 420, 2, 2],
        &[0],
        slot(0),
    );
    let doc = parse(&bytes).unwrap();
    let nodes = doc.root.as_table().unwrap();
    assert_eq!(nodes.items.len(), 4);
    assert_eq!(nodes.items[0], Value::Null);
    assert_eq!(nodes.items[1], Value::Null);
    assert_eq!(nodes.items[2].as_str(), Some("entry"));
    assert_eq!(nodes.fields.len(), 2);
    assert_eq!(nodes.fields[0].key, Value::Integer(104));
    assert_eq!(nodes.fields[1].key, Value::Integer(105));
}
