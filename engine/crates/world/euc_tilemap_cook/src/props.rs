//! Tiled's custom properties, from XML or JSON, as `euc_tilemap` property values. Colours and
//! files are text; a class property's members become `key.member`, nested as deep as they go
//! (to a limit).

use std::collections::BTreeMap;

use euc_tilemap::PropertyValue;
use serde_json::Value;

use crate::xml::Element;

pub(crate) type Props = BTreeMap<String, PropertyValue>;

/// How deep class properties may nest.
const MAX_NESTING: usize = 16;

/// The `<properties>` child of `element`, if it has one.
pub(crate) fn from_xml(element: &Element) -> Result<Props, String> {
    let mut out = Props::new();
    if let Some(list) = element.child("properties") {
        xml_into(list, "", 0, &mut out)?;
    }
    Ok(out)
}

fn xml_into(list: &Element, prefix: &str, depth: usize, out: &mut Props) -> Result<(), String> {
    if depth > MAX_NESTING {
        return Err("class properties nest too deep".into());
    }
    for p in list.children_named("property") {
        let name = p.attr("name").ok_or("a property has no name")?;
        let key = format!("{prefix}{name}");
        let kind = p.attr("type").unwrap_or("string");
        if kind == "class" {
            if let Some(members) = p.child("properties") {
                xml_into(members, &format!("{key}."), depth + 1, out)?;
            }
            continue;
        }
        let raw = p.attr("value").unwrap_or(p.text.as_str());
        out.insert(key.clone(), typed(&key, kind, raw)?);
    }
    Ok(())
}

/// A property value written as text, by its Tiled type.
fn typed(key: &str, kind: &str, raw: &str) -> Result<PropertyValue, String> {
    let bad = || format!("property {key}: {raw:?} is not a {kind}");
    Ok(match kind {
        "bool" => PropertyValue::Bool(match raw {
            "true" => true,
            "false" => false,
            _ => return Err(bad()),
        }),
        "int" => PropertyValue::Int(raw.trim().parse().map_err(|_| bad())?),
        "float" => {
            let v: f64 = raw.trim().parse().map_err(|_| bad())?;
            if !v.is_finite() {
                return Err(bad());
            }
            PropertyValue::Float(v)
        }
        "object" => PropertyValue::Object(raw.trim().parse().map_err(|_| bad())?),
        // string, color, file and any type a later Tiled adds read as text.
        _ => PropertyValue::Text(raw.to_string()),
    })
}

/// A JSON `properties` array, if `value` has one.
pub(crate) fn from_json(value: &Value) -> Result<Props, String> {
    let mut out = Props::new();
    if let Some(list) = value.get("properties") {
        let list = list.as_array().ok_or("properties is not an array")?;
        for p in list {
            let name = p
                .get("name")
                .and_then(Value::as_str)
                .ok_or("a property has no name")?;
            let kind = p.get("type").and_then(Value::as_str).unwrap_or("string");
            let v = p.get("value").unwrap_or(&Value::Null);
            if kind == "class" {
                json_member(name, v, 0, &mut out)?;
                continue;
            }
            let typed = match (kind, v) {
                ("bool", Value::Bool(b)) => PropertyValue::Bool(*b),
                ("int" | "object", Value::Number(n)) => {
                    let i = n
                        .as_i64()
                        .ok_or_else(|| format!("property {name}: {n} is not an integer"))?;
                    if kind == "object" {
                        PropertyValue::Object(
                            u32::try_from(i)
                                .map_err(|_| format!("property {name}: object id {i}"))?,
                        )
                    } else {
                        PropertyValue::Int(i)
                    }
                }
                ("float", Value::Number(n)) => PropertyValue::Float(finite(name, n)?),
                (_, Value::String(s)) if !matches!(kind, "bool" | "int" | "float" | "object") => {
                    PropertyValue::Text(s.clone())
                }
                _ => return Err(format!("property {name}: {v} is not a {kind}")),
            };
            out.insert(name.to_string(), typed);
        }
    }
    Ok(out)
}

fn finite(name: &str, n: &serde_json::Number) -> Result<f64, String> {
    n.as_f64()
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("property {name}: {n} is not a finite number"))
}

/// An untyped JSON value (a class property's member, an LDtk field) as properties under
/// `key`: numbers, bools and strings as themselves, objects as `key.member`, arrays as
/// `key.0`, `key.1`, …; null as nothing.
pub(crate) fn json_member(
    key: &str,
    v: &Value,
    depth: usize,
    out: &mut Props,
) -> Result<(), String> {
    if depth > MAX_NESTING {
        return Err(format!("property {key} nests too deep"));
    }
    match v {
        Value::Null => {}
        Value::Bool(b) => {
            out.insert(key.to_string(), PropertyValue::Bool(*b));
        }
        Value::Number(n) => {
            let value = match n.as_i64() {
                Some(i) => PropertyValue::Int(i),
                None => PropertyValue::Float(finite(key, n)?),
            };
            out.insert(key.to_string(), value);
        }
        Value::String(s) => {
            out.insert(key.to_string(), PropertyValue::Text(s.clone()));
        }
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                json_member(&format!("{key}.{i}"), item, depth + 1, out)?;
            }
        }
        Value::Object(members) => {
            // serde_json's map is sorted (no preserve_order), so this order is fixed.
            for (member, item) in members {
                json_member(&format!("{key}.{member}"), item, depth + 1, out)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_and_json_properties_agree() {
        let xml = crate::xml::parse(
            br##"<o><properties>
              <property name="b" type="bool" value="true"/>
              <property name="i" type="int" value="-3"/>
              <property name="f" type="float" value="0.5"/>
              <property name="s" value="hi"/>
              <property name="m">two
lines</property>
              <property name="c" type="color" value="#ff00ff00"/>
              <property name="o" type="object" value="7"/>
              <property name="k" type="class" propertytype="K"><properties>
                <property name="x" type="int" value="1"/>
              </properties></property>
            </properties></o>"##,
        )
        .unwrap();
        let from_xml = from_xml(&xml).unwrap();
        let json: Value = serde_json::from_str(
            r##"{"properties": [
              {"name": "b", "type": "bool", "value": true},
              {"name": "i", "type": "int", "value": -3},
              {"name": "f", "type": "float", "value": 0.5},
              {"name": "s", "type": "string", "value": "hi"},
              {"name": "m", "type": "string", "value": "two\nlines"},
              {"name": "c", "type": "color", "value": "#ff00ff00"},
              {"name": "o", "type": "object", "value": 7},
              {"name": "k", "type": "class", "propertytype": "K", "value": {"x": 1}}
            ]}"##,
        )
        .unwrap();
        assert_eq!(from_json(&json).unwrap(), from_xml);
        assert_eq!(from_xml["k.x"], PropertyValue::Int(1));
        assert_eq!(from_xml["m"], PropertyValue::Text("two\nlines".into()));
    }

    #[test]
    fn bad_values_are_refused() {
        let xml = crate::xml::parse(
            br#"<o><properties><property name="b" type="bool" value="yes"/></properties></o>"#,
        )
        .unwrap();
        assert!(from_xml(&xml).is_err());
        let json: Value =
            serde_json::from_str(r#"{"properties": [{"name": "i", "type": "int", "value": "x"}]}"#)
                .unwrap();
        assert!(from_json(&json).is_err());
    }
}
