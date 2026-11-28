//! SCRIPT-17: `detached` copies a type description so that nothing in the copy points into
//! the memory that described it, as a plugin library's descriptions are unmapped when it
//! unloads. This crate has no `unsafe`, so the test cannot free the original; it checks
//! instead that no name, slice or nested type of the copy is the original's own memory. The
//! unload itself is `euc_script`'s `plugin_reload` test, which reads a copy after the library
//! is unmapped.

use euc_reflect::{
    detached, Attr, EditorHint, FieldInfo, Reflect, TypeInfo, TypeKind, VariantInfo,
};

/// `text` on the heap, as a library's string would be in its own image.
fn owned(text: &str) -> &'static str {
    Box::leak(text.to_owned().into_boxed_str())
}

#[derive(Reflect)]
struct Leaf {
    _value: i64,
}

/// A type that holds itself through a container: the copy must end, and its list's element
/// must be its own copy.
#[derive(Reflect)]
struct Tree {
    _children: Vec<Tree>,
    _leaf: Option<Leaf>,
}

#[test]
fn a_copy_holds_none_of_the_original() {
    let names = [
        "Lap",
        "game::Lap",
        "count",
        "i64",
        "label",
        "String",
        "min",
        "1",
        "laps",
        "doc text",
        "Fast",
        "Slow",
        "m/s",
        "tip",
    ]
    .map(owned);
    let [name, path, count, i64_name, label, string, key, value, unit_name, doc, fast, slow, unit, tip] =
        names;
    let attrs: &'static [Attr] = Box::leak(Box::new([Attr {
        key,
        value: Some(value),
    }]));
    let hints: &'static [EditorHint] =
        Box::leak(Box::new([EditorHint::Unit(unit), EditorHint::Tooltip(tip)]));
    let fields: &'static [FieldInfo] = Box::leak(Box::new([
        FieldInfo::new(count, i64_name)
            .with_attrs(attrs)
            .with_hints(hints)
            .with_doc(doc)
            .with_type_info(<i64 as Reflect>::type_info),
        FieldInfo::new(label, string).with_optional(true),
    ]));
    let variant_fields: &'static [FieldInfo] =
        Box::leak(Box::new([FieldInfo::new(unit_name, i64_name)]));
    let variants: &'static [VariantInfo] = Box::leak(Box::new([
        VariantInfo::new(fast, variant_fields),
        VariantInfo::new(slow, &[]),
    ]));
    let original: &'static TypeInfo = Box::leak(Box::new(
        TypeInfo::leaf(name, TypeKind::Struct)
            .with_path(path)
            .with_fields(fields)
            .with_variants(variants)
            .with_attrs(attrs)
            .with_version(3),
    ));
    let expected = format!("{original:?}");
    let copy = detached(original);
    assert_eq!(copy, original);
    // Nothing in the copy is the original's memory.
    let same = |a: &str, b: &str| !a.is_empty() && std::ptr::eq(a.as_ptr(), b.as_ptr());
    for (mine, theirs) in [
        (copy.name, original.name),
        (copy.path, original.path),
        (copy.attrs[0].key, original.attrs[0].key),
        (copy.fields[0].name, original.fields[0].name),
        (copy.fields[0].type_name, original.fields[0].type_name),
        (copy.fields[0].doc, original.fields[0].doc),
        (copy.variants[0].name, original.variants[0].name),
        (
            copy.variants[0].fields[0].name,
            original.variants[0].fields[0].name,
        ),
    ] {
        assert!(!same(mine, theirs), "{mine} is the original's");
    }
    assert!(!std::ptr::eq(copy.fields, original.fields));
    assert!(!std::ptr::eq(copy.variants, original.variants));
    assert!(!std::ptr::eq(
        copy.fields[0].attrs,
        original.fields[0].attrs
    ));
    assert!(!std::ptr::eq(
        copy.fields[0].field_type().unwrap(),
        <i64 as Reflect>::type_info()
    ));
    assert_eq!(format!("{copy:?}"), expected);
    assert_eq!(copy.attr("min"), Some(Some("1")));
    let first = &copy.fields[0];
    assert_eq!(first.field_type().map(|t| t.path), Some("i64"));
    assert_eq!(
        first.hints().collect::<Vec<_>>(),
        [EditorHint::Unit("m/s"), EditorHint::Tooltip("tip")]
    );
    assert_eq!(first.doc, "doc text");
    assert!(copy.fields[1].optional && copy.fields[1].field_type().is_none());
    assert_eq!(copy.variants[0].fields[0].name, "laps");
}

#[test]
fn a_type_that_holds_itself_is_copied_once() {
    let info = <Tree as Reflect>::type_info();
    let copy = detached(info);
    assert_eq!(copy, info);
    assert!(!std::ptr::eq(copy, info), "a copy, not the original");
    let children = copy
        .field("_children")
        .and_then(FieldInfo::field_type)
        .unwrap();
    assert_eq!(children.kind, TypeKind::List);
    let element = children.element_type().unwrap();
    assert!(
        std::ptr::eq(element, copy),
        "the element is the copy itself"
    );
    let leaf = copy
        .field("_leaf")
        .and_then(FieldInfo::field_type)
        .and_then(TypeInfo::element_type)
        .unwrap();
    assert_eq!(leaf, <Leaf as Reflect>::type_info());
    assert!(!std::ptr::eq(leaf, <Leaf as Reflect>::type_info()));
    // The same description again gives the same copy, so registering a type in many worlds
    // keeps one copy.
    assert!(std::ptr::eq(detached(info), copy));
    // And a copy's own description is the original's, so copying a copy gives that copy.
    assert!(std::ptr::eq(detached(copy), copy));
}
