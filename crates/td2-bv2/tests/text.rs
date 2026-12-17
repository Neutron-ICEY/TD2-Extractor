use td2_bv2::{BvError, Format, MAX_INPUT_BYTES, TextureSlot, Value, parse};

fn text(source: &str) -> td2_bv2::Document {
    let doc = parse(source.as_bytes()).unwrap();
    assert_eq!(doc.format, Format::Juice);
    assert!(doc.binary.is_none());
    let mut out = Vec::new();
    doc.write_text(&mut out).unwrap();
    assert_eq!(source.as_bytes(), out);
    let encoded = serde_json::to_vec_pretty(&doc).unwrap();
    let decoded: serde_json::Value = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(decoded["source"], source);
    doc
}

#[test]
fn includes_nested_declarations_attributes_and_inheritance() {
    let source = concat!(
        "\u{feff}// comment\r\n",
        "include ./common.juice\r\n",
        "include \"a folder/base.mitem\"\r\n",
        "Item Sample < uid=abcdef00000000000000000000000001 > : Parent\n",
        "{\n",
        "  myName \"Text = \\\"\u{4f60}\u{597d}\\\"\" /* retained */\n",
        "  myActive TRUE\n",
        "  myCost -3\n",
        "  myRatio 0.75\n",
        "  myLink < uid=ABCDEF00000000000000000000000002 > = Other\n",
        "  myRefs {\n",
        "    file 0 \"dir\\new\\test.dds\"\n",
        "    file \"New file (1)\" \"dir/items.mitem\"\n",
        "    Tag \"tag name\" Example\n",
        "    Entry Child { myUID ABCDEF00000000000000000000000003 }\n",
        "  }\n",
        "}\n",
        "Item Another {}\n",
    );
    let doc = text(source);
    let fields = &doc.root.as_table().unwrap().fields;
    assert_eq!(fields.len(), 4);
    let decl = fields[2].declaration.as_ref().unwrap();
    assert_eq!(decl.arguments, [Value::Symbol("Sample".into())]);
    assert_eq!(decl.base.as_deref(), Some("Parent"));
    assert_eq!(decl.attributes[0].key.as_str(), Some("uid"));
    let item = doc.root.get("Item").unwrap();
    assert_eq!(
        item.get("myName").unwrap().as_str(),
        Some("Text = \"\u{4f60}\u{597d}\"")
    );
    assert_eq!(item.get("myActive"), Some(&Value::Bool(true)));
    assert_eq!(item.get("myCost"), Some(&Value::Integer(-3)));
    assert_eq!(item.get("myRatio"), Some(&Value::Float(0.75)));
    assert_eq!(item.get("myLink").unwrap().as_str(), Some("Other"));
    let refs = item.get("myRefs").unwrap().as_table().unwrap();
    assert_eq!(
        refs.fields[0].declaration.as_ref().unwrap().arguments,
        [Value::Integer(0)]
    );
    assert!(matches!(&refs.fields[0].value, Value::File(_)));
    assert_eq!(refs.fields[2].value.as_str(), Some("Example"));
    assert_eq!(
        doc.resource_ids(),
        [
            "abcdef00000000000000000000000001",
            "ABCDEF00000000000000000000000002",
            "ABCDEF00000000000000000000000003",
        ]
    );
    assert_eq!(
        doc.resource_paths(),
        [
            "./common.juice",
            "a folder/base.mitem",
            "dir\\new\\test.dds",
            "dir/items.mitem",
        ]
    );
}

#[test]
fn lists_and_enums_keep_unassigned_members_distinct_from_null() {
    let doc = text(
        "enum T { A\nB }\nlist Members { Item < kind=Entry > }\nclass Entry { string title \"\" }",
    );
    let options = doc.root.get("enum").unwrap().as_table().unwrap();
    assert_eq!(
        options.items,
        [Value::Symbol("A".into()), Value::Symbol("B".into())]
    );
    assert_eq!(
        doc.root.get("list").unwrap().get("Item"),
        Some(&Value::Unassigned)
    );
    let include = text("include base.fruit\n");
    assert_eq!(include.resource_paths(), ["base.fruit"]);
}

#[test]
fn mixed_table_keys_numeric_tuples_and_layer_sections() {
    let doc = text(concat!(
        "{ header = { name = 'a \"quoted\" name', flags = 1 -2 3, }, }\n\0",
        "{ F\"texture/a.dds\", [4] = #&0123456789ABCDEF0123456789ABCDEF, }",
        "{ [#fedcba9876543210fedcba9876543210] = { pos = -2 .5 3e1 0, }, value = F\"\", }",
    ));
    let Value::Sections(sections) = &doc.root else {
        panic!("expected layer sections")
    };
    assert_eq!(sections.len(), 3);
    let header = sections[0].get("header").unwrap();
    assert_eq!(
        header.get("name").unwrap().as_str(),
        Some("a \"quoted\" name")
    );
    assert_eq!(
        header.get("flags"),
        Some(&Value::IntegerVector(vec![1, -2, 3]))
    );
    let mixed = sections[1].as_table().unwrap();
    assert_eq!(mixed.items.len(), 1);
    assert_eq!(mixed.fields[0].key, Value::Integer(4));
    assert!(matches!(&mixed.fields[0].value, Value::UidRef(_)));
    let field = &sections[2].as_table().unwrap().fields[0];
    assert_eq!(
        field.value.get("pos"),
        Some(&Value::FloatVector(vec![-2.0, 0.5, 30.0, 0.0]))
    );
    assert_eq!(doc.resource_paths(), ["texture/a.dds"]);
    assert_eq!(
        doc.resource_ids(),
        [
            "0123456789ABCDEF0123456789ABCDEF",
            "fedcba9876543210fedcba9876543210"
        ]
    );
}

#[test]
fn named_and_indexed_material_bindings_preserve_empty_and_repeated_slots() {
    let doc = text(
        r#"{
        Parent = "a/base.mmaterial",
        textures = {
            { name = "Repeat", value = F"misc/a.dds" },
            { name = "Repeat", value = "" },
            { name = "", value = null },
            [8] = { name = "Repeat", value = "misc/a.dds" },
        },
        Textures = { { index = 0, texture = F"misc/b.dds" } },
    }"#,
    );
    assert!(doc.is_material());
    assert_eq!(doc.parent_material(), Some("a/base.mmaterial"));
    let slot = |name: &str, path: &str| TextureSlot {
        slot: name.into(),
        path: path.into(),
    };
    assert_eq!(
        doc.checked_texture_slots().unwrap(),
        [
            slot("Repeat", "misc/a.dds"),
            slot("Repeat", ""),
            slot("", ""),
            slot("Repeat", "misc/a.dds"),
            slot("0", "misc/b.dds"),
        ]
    );
    assert_eq!(
        doc.resource_paths(),
        ["a/base.mmaterial", "misc/a.dds", "misc/a.dds", "misc/b.dds"]
    );
    for empty in [
        "{textures={}}",
        "{Parent=\"a.mmaterial\"}",
        "{shaderFile=F\"shader.mshader\"}",
    ] {
        assert!(text(empty).checked_texture_slots().unwrap().is_empty());
    }
}

#[test]
fn malformed_materials_do_not_succeed_as_empty_exports() {
    for invalid in [
        "{}",
        "{textures={1}}",
        "{textures={{name=A}}}",
        "{textures={{value=F\"a.dds\"}}}",
        "{textures={{name=A, name=B, value=F\"a.dds\"}}}",
        "{textures={{name=A, value=1}}}",
        "{Textures={{index=\"0\",texture=\"a.dds\"}}}",
        "{textures={}, Parent=3}",
        "{textures={}, Parent=\"a\", Parent=\"b\"}",
        "{textures={}, textures=null}",
    ] {
        assert!(
            matches!(
                text(invalid).checked_texture_slots(),
                Err(BvError::Material(_))
            ),
            "{invalid}"
        );
    }
}

#[test]
fn rejects_truncation_corruption_non_finite_and_unrecognized_input() {
    for bad in [
        "",
        "\r\n",
        "// only a comment",
        "plain text",
        "a b {",
        "a { b }",
        "include",
        "include a b",
        "include a { }",
        "item X < uid=abc",
        "item X : base",
        "x { z = }",
        "x { y 1\n",
        "{ [x] 9 }",
        "{ x = #BAD }",
        "{x=3e999}",
        "{a=inf}",
        "{a=NaN}",
        "{tuple=2 3e39}",
        "{v=0 1 2 3 4}",
        "{1.2.3}",
        "{ /* unclosed",
        "{ \"unterminated",
        "{x=\"a\\",
        "{} junk",
        "{}{}",
        "{}\0",
        "{}\0{",
        "\0{}",
        "{}\0{}\0{}",
        "{}\0{}junk",
        "{}\u{1}",
        "class A {} /*",
        "[]",
        "{\"x\": 0}",
        "<xml/>",
    ] {
        assert!(parse(bad.as_bytes()).is_err(), "{bad:?}");
    }
    assert!(parse(&[b'{', 0x80, b'}']).is_err());
    assert_eq!(parse(b"{x=").unwrap_err().code(), "bv2_truncated");
}

#[test]
fn bounds_input_tokens_nodes_depth_and_nested_json() {
    let nested = |n| format!("{}0{}", "{x=".repeat(n), "}".repeat(n));
    text(&nested(28));
    for input in [
        nested(29),
        format!("{{{}}}", "1,".repeat(131_072)),
        format!("{{\"{}\"}}", "a".repeat(1024 * 1024)),
        format!("{}{}", "a {".repeat(29), "}".repeat(29)),
    ] {
        assert_eq!(parse(input.as_bytes()).unwrap_err().code(), "bv2_limit");
    }
    assert_eq!(
        parse(&vec![0; MAX_INPUT_BYTES + 1]).unwrap_err().code(),
        "bv2_limit"
    );
}
