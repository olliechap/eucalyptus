//! Inspector generation without a toolkit: a schema per field, rows built from reflected
//! values, multi-edit, and validation.
//!
//! The studio draws the rows with its widgets, following the spec's table: numbers with their
//! range and unit, toggles, text, choices as dropdowns, three-number vectors, colour swatches,
//! nested structs and lists. When several targets are selected a field whose values differ
//! shows as [`Shown::Mixed`] (drawn `—`); an edit writes the same value to every target in one
//! transaction (the `inspector.set` command). A value outside the field's rules is rejected with
//! a reason a person can act on. It is never clamped.

use euc_reflect::settings::{Kind, Scope, Setting, SettingValue};
use euc_reflect::{Path, Value};
use serde_json::Value as Json;

use crate::ids::DocumentId;
use crate::transaction::TxTarget;

/// One option of a [`FieldKind::Choice`].
#[derive(Clone, Debug, PartialEq)]
pub struct ChoiceOption {
    /// What is stored.
    pub value: String,
    /// What a person reads.
    pub label: String,
    /// Why it cannot be picked yet, such as the phase it arrives in.
    pub disabled: Option<String>,
}

/// What a field holds, which picks its widget.
#[derive(Clone, Debug, PartialEq)]
pub enum FieldKind {
    Bool,
    Int {
        min: Option<i64>,
        max: Option<i64>,
        unit: Option<String>,
    },
    Float {
        min: Option<f64>,
        max: Option<f64>,
        unit: Option<String>,
    },
    Text {
        multiline: bool,
    },
    /// One of a list, stored as text or as an enum variant without data.
    Choice(Vec<ChoiceOption>),
    /// Three numbers.
    Vec3 {
        unit: Option<String>,
    },
    /// Linear RGB, or RGBA with `alpha`, each from 0. Above 1 is HDR intensity.
    Color {
        alpha: bool,
    },
    Struct(Vec<FieldSchema>),
    List(Box<FieldSchema>),
}

impl FieldKind {
    fn unit(&self) -> Option<&str> {
        match self {
            FieldKind::Int { unit, .. }
            | FieldKind::Float { unit, .. }
            | FieldKind::Vec3 { unit } => unit.as_deref(),
            _ => None,
        }
    }
}

/// One field.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldSchema {
    /// The name in the value, used in paths.
    pub name: String,
    /// What a person reads.
    pub label: String,
    pub kind: FieldKind,
    pub help: String,
    /// Why it cannot be changed here, or `None` when it can.
    pub read_only: Option<String>,
}

impl FieldSchema {
    pub fn new(name: impl Into<String>, label: impl Into<String>, kind: FieldKind) -> Self {
        Self {
            name: name.into(),
            label: label.into(),
            kind,
            help: String::new(),
            read_only: None,
        }
    }

    pub fn help(mut self, help: impl Into<String>) -> Self {
        self.help = help.into();
        self
    }

    pub fn read_only(mut self, why: impl Into<String>) -> Self {
        self.read_only = Some(why.into());
        self
    }
}

/// One thing the inspector shows: what it is, how to edit it, and its value now.
#[derive(Clone, Debug, PartialEq)]
pub struct InspectTarget {
    pub target: TxTarget,
    pub document: DocumentId,
    pub title: String,
    /// The schema of the whole value; its `name` is unused.
    pub schema: FieldSchema,
    pub value: Value,
}

/// What a row shows for every selected target.
#[derive(Clone, Debug, PartialEq)]
pub enum Shown {
    /// Every target holds this value.
    Same(Value),
    /// The targets differ; drawn as `—`.
    Mixed,
}

impl Shown {
    pub fn value(&self) -> Option<&Value> {
        match self {
            Shown::Same(value) => Some(value),
            Shown::Mixed => None,
        }
    }
}

/// One row of the inspector.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// Where the field is inside the value.
    pub path: Path,
    /// How far it is indented: 0 for a top-level field.
    pub depth: usize,
    pub schema: FieldSchema,
    pub shown: Shown,
    /// A struct or list heading; its fields follow as deeper rows.
    pub heading: bool,
}

/// The rows for `schema` over the values of every selected target. A struct opens into its
/// fields; a list into its elements when every target's list is as long; anything else is one
/// row.
pub fn rows(schema: &FieldSchema, values: &[Value]) -> Vec<Row> {
    let mut out = Vec::new();
    let refs: Vec<&Value> = values.iter().collect();
    match &schema.kind {
        // The whole value is a struct: list its fields at the top level.
        FieldKind::Struct(fields) => {
            for field in fields {
                push_rows(field, &Path::root().field(&field.name), &refs, 0, &mut out)
            }
        }
        _ => push_rows(schema, &Path::root(), &refs, 0, &mut out),
    }
    out
}

fn push_rows(
    schema: &FieldSchema,
    path: &Path,
    values: &[&Value],
    depth: usize,
    out: &mut Vec<Row>,
) {
    let here: Vec<Option<&Value>> = values.iter().map(|value| path.get(value)).collect();
    let shown = common(&here);
    match &schema.kind {
        FieldKind::Struct(fields) => {
            out.push(Row {
                path: path.clone(),
                depth,
                schema: schema.clone(),
                shown,
                heading: true,
            });
            for field in fields {
                push_rows(
                    field,
                    &path.clone().field(&field.name),
                    values,
                    depth + 1,
                    out,
                );
            }
        }
        FieldKind::List(element) => {
            let lens: Vec<Option<usize>> = here
                .iter()
                .map(|value| match value {
                    Some(Value::List(items)) => Some(items.len()),
                    _ => None,
                })
                .collect();
            let same_len = lens
                .first()
                .copied()
                .flatten()
                .filter(|_| lens.windows(2).all(|pair| pair[0] == pair[1]));
            out.push(Row {
                path: path.clone(),
                depth,
                schema: schema.clone(),
                shown: if same_len.is_some() {
                    shown
                } else {
                    Shown::Mixed
                },
                heading: true,
            });
            for index in 0..same_len.unwrap_or(0) {
                let mut item = (**element).clone();
                item.label = format!("{} {}", element.label, index + 1);
                push_rows(
                    &item,
                    &path.clone().index(index as u32),
                    values,
                    depth + 1,
                    out,
                );
            }
        }
        _ => out.push(Row {
            path: path.clone(),
            depth,
            schema: schema.clone(),
            shown,
            heading: false,
        }),
    }
}

/// The value every target holds, or [`Shown::Mixed`].
fn common(values: &[Option<&Value>]) -> Shown {
    match values.split_first() {
        Some((Some(first), rest))
            if rest
                .iter()
                .all(|other| other.is_some_and(|other| euc_reflect::patch::same(first, other))) =>
        {
            Shown::Same((*first).clone())
        }
        _ => Shown::Mixed,
    }
}

fn with_unit(number: String, unit: Option<&str>) -> String {
    match unit {
        Some("%") => format!("{number}%"),
        Some(unit) => format!("{number} {unit}"),
        None => number,
    }
}

fn trim(number: f64) -> String {
    euc_reflect::settings::trim_float(number)
}

/// Checks a value against a field's rules. The error says what is allowed.
pub fn validate(kind: &FieldKind, value: &Value) -> Result<(), String> {
    let unit = kind.unit();
    match (kind, value) {
        (FieldKind::Bool, Value::Bool(_)) | (FieldKind::Text { .. }, Value::Str(_)) => Ok(()),
        (FieldKind::Int { min, max, .. }, Value::I32(_) | Value::I64(_)) => {
            let number = match value {
                Value::I32(n) => i64::from(*n),
                Value::I64(n) => *n,
                _ => 0,
            };
            range(
                number as f64,
                min.map(|m| m as f64),
                max.map(|m| m as f64),
                unit,
            )
        }
        (FieldKind::Float { min, max, .. }, _) if value.as_f64().is_some() => {
            let number = value.as_f64().unwrap_or_default();
            if !number.is_finite() {
                return Err("Must be a finite number.".into());
            }
            range(number, *min, *max, unit)
        }
        (FieldKind::Choice(options), Value::Str(text))
        | (FieldKind::Choice(options), Value::Enum { variant: text, .. }) => {
            match options.iter().find(|option| &option.value == text) {
                Some(ChoiceOption {
                    disabled: Some(why),
                    ..
                }) => Err(why.clone()),
                Some(_) => Ok(()),
                None => {
                    let names: Vec<&str> = options.iter().map(|o| o.label.as_str()).collect();
                    Err(format!("Must be one of {}.", names.join(", ")))
                }
            }
        }
        (FieldKind::Vec3 { .. }, Value::List(items)) => {
            if items.len() != 3 {
                return Err(format!("Must be three numbers, not {}.", items.len()));
            }
            if items
                .iter()
                .any(|item| !item.as_f64().is_some_and(f64::is_finite))
            {
                return Err("Each part must be a finite number.".into());
            }
            Ok(())
        }
        (FieldKind::Color { alpha }, Value::List(items)) => {
            let want = if *alpha { 4 } else { 3 };
            if items.len() != want {
                return Err(format!(
                    "A colour has {want} parts here, not {}.",
                    items.len()
                ));
            }
            for item in items {
                match item.as_f64() {
                    Some(c) if c.is_finite() && c >= 0.0 => {}
                    _ => return Err("Each colour part must be 0 or more.".into()),
                }
            }
            if *alpha && items[3].as_f64().is_some_and(|a| a > 1.0) {
                return Err("Opacity must be between 0 and 1.".into());
            }
            Ok(())
        }
        (FieldKind::Struct(fields), Value::Struct { .. }) => {
            for field in fields {
                if let Some(inner) = value.field(&field.name) {
                    validate(&field.kind, inner)
                        .map_err(|why| format!("{}: {why}", field.label))?;
                }
            }
            Ok(())
        }
        (FieldKind::List(element), Value::List(items)) => {
            for (at, item) in items.iter().enumerate() {
                validate(&element.kind, item)
                    .map_err(|why| format!("{} {}: {why}", element.label, at + 1))?;
            }
            Ok(())
        }
        (FieldKind::Int { .. }, Value::F32(_) | Value::F64(_)) => {
            Err("Must be a whole number.".into())
        }
        _ => Err(format!(
            "Expected {}, not {}.",
            expects(kind),
            value.kind_name()
        )),
    }
}

fn expects(kind: &FieldKind) -> &'static str {
    match kind {
        FieldKind::Bool => "on or off",
        FieldKind::Int { .. } => "a whole number",
        FieldKind::Float { .. } => "a number",
        FieldKind::Text { .. } => "text",
        FieldKind::Choice(_) => "one of the choices",
        FieldKind::Vec3 { .. } => "three numbers",
        FieldKind::Color { .. } => "a colour",
        FieldKind::Struct(_) => "a group of fields",
        FieldKind::List(_) => "a list",
    }
}

fn range(
    number: f64,
    min: Option<f64>,
    max: Option<f64>,
    unit: Option<&str>,
) -> Result<(), String> {
    let show = |n: f64| with_unit(trim(n), unit);
    match (min, max) {
        (Some(min), Some(max)) if number < min || number > max => Err(format!(
            "Must be between {} and {}. {} is too {}.",
            trim(min),
            show(max),
            show(number),
            if number < min { "low" } else { "high" }
        )),
        (Some(min), None) if number < min => Err(format!("Must be at least {}.", show(min))),
        (None, Some(max)) if number > max => Err(format!("Must be at most {}.", show(max))),
        _ => Ok(()),
    }
}

/// Reads what a person typed into a number field. `1,5` reads as 1.5; a trailing unit is
/// allowed.
pub fn parse_number(text: &str, unit: Option<&str>) -> Result<f64, String> {
    let mut text = text.trim();
    if let Some(unit) = unit {
        text = text.strip_suffix(unit).unwrap_or(text).trim_end();
    }
    let text = text.replace(',', ".");
    text.parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
        .ok_or_else(|| format!("\u{201c}{}\u{201d} is not a number.", text.trim()))
}

/// Turns JSON into a value shaped like `like`: the same number widths, struct names and list
/// element kinds. With `like` absent or [`Value::Unit`] the JSON's own shape is used.
pub fn value_from_json(json: &Json, like: Option<&Value>) -> Result<Value, String> {
    let like = like.filter(|like| **like != Value::Unit);
    let whole = |json: &Json| -> Result<i64, String> {
        json.as_i64()
            .or_else(|| {
                json.as_f64()
                    .filter(|f| f.fract() == 0.0 && f.abs() < 9.0e15)
                    .map(|f| f as i64)
            })
            .ok_or_else(|| "Must be a whole number.".to_string())
    };
    let number = |json: &Json| json.as_f64().ok_or_else(|| "Must be a number.".to_string());
    Ok(match (like, json) {
        (_, Json::Null) => Value::Unit,
        (Some(Value::Bool(_)) | None, Json::Bool(b)) => Value::Bool(*b),
        (Some(Value::I32(_)), _) => Value::I32(
            i32::try_from(whole(json)?).map_err(|_| "The number is too large.".to_string())?,
        ),
        (Some(Value::I64(_)), _) => Value::I64(whole(json)?),
        (Some(Value::F32(_)), _) => Value::F32(number(json)? as f32),
        (Some(Value::F64(_)), _) => Value::F64(number(json)?),
        (Some(Value::Str(_)) | None, Json::String(text)) => Value::Str(text.clone()),
        (None, Json::Number(n)) => match n.as_i64() {
            Some(i) => Value::I64(i),
            None => Value::F64(number(json)?),
        },
        (Some(Value::List(items)), Json::Array(array)) => Value::List(
            array
                .iter()
                .enumerate()
                .map(|(at, item)| value_from_json(item, items.get(at).or(items.first())))
                .collect::<Result<_, _>>()?,
        ),
        (None, Json::Array(array)) => Value::List(
            array
                .iter()
                .map(|item| value_from_json(item, None))
                .collect::<Result<_, _>>()?,
        ),
        (Some(Value::Struct { name, fields }), Json::Object(object)) => {
            if let Some(unknown) = object
                .keys()
                .find(|key| !fields.iter().any(|(f, _)| f == *key))
            {
                return Err(format!("{name} has no field \u{201c}{unknown}\u{201d}."));
            }
            Value::Struct {
                name: name.clone(),
                fields: fields
                    .iter()
                    .map(|(field, old)| {
                        let value = match object.get(field) {
                            Some(json) => value_from_json(json, Some(old))?,
                            None => old.clone(),
                        };
                        Ok((field.clone(), value))
                    })
                    .collect::<Result<_, String>>()?,
            }
        }
        (None, Json::Object(object)) => Value::Struct {
            name: String::new(),
            fields: object
                .iter()
                .map(|(key, json)| Ok((key.clone(), value_from_json(json, None)?)))
                .collect::<Result<_, String>>()?,
        },
        (Some(Value::Enum { .. }), Json::String(variant)) => Value::Enum {
            variant: variant.clone(),
            payload: Box::new(Value::Unit),
        },
        (Some(Value::Enum { variant, payload }), Json::Object(object)) => {
            let name = object
                .get("variant")
                .and_then(Json::as_str)
                .unwrap_or(variant);
            let like = (name == variant).then_some(&**payload);
            Value::Enum {
                variant: name.to_string(),
                payload: Box::new(match object.get("payload") {
                    Some(json) => value_from_json(json, like)?,
                    None => Value::Unit,
                }),
            }
        }
        (Some(like), _) => {
            return Err(format!(
                "Expected {}, not {}.",
                like.kind_name(),
                json_kind(json)
            ))
        }
    })
}

fn json_kind(json: &Json) -> &'static str {
    match json {
        Json::Null => "nothing",
        Json::Bool(_) => "on or off",
        Json::Number(_) => "a number",
        Json::String(_) => "text",
        Json::Array(_) => "a list",
        Json::Object(_) => "an object",
    }
}

/// A value as a person reads it in one line: `144 Hz`, `on`, `(1, 0, 2.5)`.
pub fn display(kind: &FieldKind, value: &Value) -> String {
    match (kind, value) {
        (_, Value::Unit) => "not set".into(),
        (_, Value::Bool(b)) => if *b { "on" } else { "off" }.into(),
        (FieldKind::Choice(options), Value::Str(text) | Value::Enum { variant: text, .. }) => {
            options
                .iter()
                .find(|option| &option.value == text)
                .map_or_else(|| text.clone(), |option| option.label.clone())
        }
        (_, Value::Str(text)) => text.clone(),
        (_, Value::List(items))
            if matches!(kind, FieldKind::Vec3 { .. } | FieldKind::Color { .. }) =>
        {
            let parts: Vec<String> = items
                .iter()
                .map(|item| item.as_f64().map_or_else(|| "?".into(), trim))
                .collect();
            with_unit(format!("({})", parts.join(", ")), kind.unit())
        }
        (_, Value::List(items)) => format!("{} items", items.len()),
        (_, Value::Struct { fields, .. }) => format!("{} fields", fields.len()),
        (_, Value::Enum { variant, .. }) => variant.clone(),
        (_, number) => number
            .as_f64()
            .map(|n| with_unit(trim(n), kind.unit()))
            .unwrap_or_default(),
    }
}

/// A setting's saved value as a reflected value.
pub fn setting_to_value(value: &SettingValue) -> Value {
    match value {
        SettingValue::Bool(b) => Value::Bool(*b),
        SettingValue::Int(i) => Value::I64(*i),
        SettingValue::Float(f) => Value::F64(*f),
        SettingValue::Text(text) => Value::Str(text.clone()),
    }
}

/// The setting value a reflected value stands for. [`Value::Unit`] means not saved.
pub fn value_to_setting(value: &Value) -> Option<SettingValue> {
    Some(match value {
        Value::Bool(b) => SettingValue::Bool(*b),
        Value::I32(i) => SettingValue::Int(i64::from(*i)),
        Value::I64(i) => SettingValue::Int(*i),
        Value::F32(f) => SettingValue::Float(f64::from(*f)),
        Value::F64(f) => SettingValue::Float(*f),
        Value::Str(text) => SettingValue::Text(text.clone()),
        Value::Enum { variant, .. } => SettingValue::Text(variant.clone()),
        _ => return None,
    })
}

/// The inspector schema for a setting. `read_only` comes from the host, which knows whether it
/// can save the setting here.
pub fn setting_schema(setting: &Setting, read_only: Option<String>) -> FieldSchema {
    let unit = setting.unit.clone();
    let kind = match &setting.kind {
        Kind::Toggle => FieldKind::Bool,
        Kind::Int { min, max } => FieldKind::Int {
            min: Some(*min),
            max: Some(*max),
            unit,
        },
        Kind::Float { min, max } => FieldKind::Float {
            min: Some(*min),
            max: Some(*max),
            unit,
        },
        Kind::Choice(choices) => FieldKind::Choice(
            choices
                .iter()
                .map(|choice| ChoiceOption {
                    value: choice.value.clone(),
                    label: choice.name.clone(),
                    disabled: (!setting.option_live(choice)).then(|| {
                        format!(
                            "{} arrives in phase {}.",
                            choice.name,
                            choice.phase.unwrap_or(setting.phase)
                        )
                    }),
                })
                .collect(),
        ),
        Kind::Text => FieldKind::Text { multiline: false },
    };
    FieldSchema {
        name: setting.key.clone(),
        label: setting.name.clone(),
        kind,
        help: setting.help.clone(),
        read_only,
    }
}

/// Why a setting cannot be changed from the editor, when the reason is the setting itself.
pub fn setting_blocked(setting: &Setting) -> Option<String> {
    if !setting.live {
        return Some(format!(
            "Not built yet. It arrives in phase {}.",
            setting.phase
        ));
    }
    (setting.scope == Scope::Session)
        .then(|| "Set while playing, in a play or headless session. Never saved.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn transform() -> FieldSchema {
        FieldSchema::new(
            "",
            "Light",
            FieldKind::Struct(vec![
                FieldSchema::new(
                    "range",
                    "Range",
                    FieldKind::Float {
                        min: Some(0.0),
                        max: Some(100.0),
                        unit: Some("m".into()),
                    },
                ),
                FieldSchema::new("on", "On", FieldKind::Bool),
                FieldSchema::new(
                    "tags",
                    "Tags",
                    FieldKind::List(Box::new(FieldSchema::new(
                        "tag",
                        "Tag",
                        FieldKind::Text { multiline: false },
                    ))),
                ),
            ]),
        )
    }

    fn light(range: f32, on: bool, tags: &[&str]) -> Value {
        Value::Struct {
            name: "Light".into(),
            fields: vec![
                ("range".into(), Value::F32(range)),
                ("on".into(), Value::Bool(on)),
                (
                    "tags".into(),
                    Value::List(tags.iter().map(|t| Value::Str(t.to_string())).collect()),
                ),
            ],
        }
    }

    #[test]
    fn differing_fields_show_as_mixed() {
        let rows = rows(
            &transform(),
            &[light(5.0, true, &["a"]), light(8.0, true, &["b"])],
        );
        let by_path = |path: &str| {
            rows.iter()
                .find(|row| row.path.to_string() == path)
                .unwrap_or_else(|| panic!("no row {path}"))
        };
        assert_eq!(by_path("/range").shown, Shown::Mixed);
        assert_eq!(by_path("/on").shown, Shown::Same(Value::Bool(true)));
        assert!(by_path("/tags").heading);
        assert_eq!(by_path("/tags/0").shown, Shown::Mixed);
        assert_eq!(by_path("/tags/0").schema.label, "Tag 1");
        // Lists of different lengths do not open.
        let rows = super::rows(
            &transform(),
            &[light(5.0, true, &["a"]), light(5.0, true, &[])],
        );
        assert!(rows.iter().all(|row| row.path.to_string() != "/tags/0"));
        assert_eq!(
            rows.iter()
                .find(|r| r.path.to_string() == "/range")
                .unwrap()
                .shown,
            Shown::Same(Value::F32(5.0))
        );
    }

    #[test]
    fn invalid_values_are_rejected_with_a_reason_and_never_clamped() {
        let fps = FieldKind::Int {
            min: Some(30),
            max: Some(360),
            unit: Some("Hz".into()),
        };
        assert_eq!(
            validate(&fps, &Value::I64(400)),
            Err("Must be between 30 and 360 Hz. 400 Hz is too high.".into())
        );
        assert_eq!(
            validate(&fps, &Value::F64(60.5)),
            Err("Must be a whole number.".into())
        );
        assert!(validate(&fps, &Value::I64(144)).is_ok());
        let choice = FieldKind::Choice(vec![
            ChoiceOption {
                value: "default".into(),
                label: "Default".into(),
                disabled: None,
            },
            ChoiceOption {
                value: "unreal".into(),
                label: "Unreal-like".into(),
                disabled: Some("Unreal-like arrives in phase 5.".into()),
            },
        ]);
        assert_eq!(
            validate(&choice, &Value::Str("unreal".into())),
            Err("Unreal-like arrives in phase 5.".into())
        );
        assert!(validate(&choice, &Value::Str("vim".into())).is_err());
        let color = FieldKind::Color { alpha: true };
        assert!(validate(&color, &Value::List(vec![Value::F32(2.0); 3])).is_err());
        let mut rgba = vec![Value::F32(4.0); 3];
        rgba.push(Value::F32(0.5));
        assert!(
            validate(&color, &Value::List(rgba)).is_ok(),
            "HDR is allowed"
        );
        assert!(validate(
            &FieldKind::Vec3 { unit: None },
            &Value::List(vec![Value::F32(f32::NAN); 3])
        )
        .is_err());
        let nested = validate(&transform().kind, &light(500.0, true, &[])).unwrap_err();
        assert!(
            nested.starts_with("Range: Must be between 0 and 100 m."),
            "{nested}"
        );
    }

    #[test]
    fn json_takes_the_shape_of_the_value_it_replaces() {
        let old = light(5.0, true, &["a"]);
        let new = value_from_json(&json!({"range": 7, "tags": ["x", "y"]}), Some(&old)).unwrap();
        assert_eq!(new, light(7.0, true, &["x", "y"]));
        assert!(value_from_json(&json!({"colour": 1}), Some(&old)).is_err());
        assert_eq!(
            value_from_json(&json!(3), Some(&Value::I32(0))),
            Ok(Value::I32(3))
        );
        assert!(value_from_json(&json!(3.5), Some(&Value::I32(0))).is_err());
        assert_eq!(value_from_json(&json!(60), None), Ok(Value::I64(60)));
        assert_eq!(
            value_from_json(&json!(1.5), Some(&Value::Unit)),
            Ok(Value::F64(1.5))
        );
        assert_eq!(value_from_json(&json!(null), None), Ok(Value::Unit));
        assert!(value_from_json(&json!("x"), Some(&Value::Bool(true))).is_err());
        assert_eq!(parse_number(" 1,5 m", Some("m")), Ok(1.5));
        assert!(parse_number("fast", None).is_err());
    }

    #[test]
    fn values_read_as_people_write_them() {
        let fps = FieldKind::Int {
            min: None,
            max: None,
            unit: Some("Hz".into()),
        };
        assert_eq!(display(&fps, &Value::I64(144)), "144 Hz");
        assert_eq!(display(&FieldKind::Bool, &Value::Bool(false)), "off");
        assert_eq!(
            display(
                &FieldKind::Vec3 {
                    unit: Some("m".into())
                },
                &Value::List(vec![Value::F32(1.0), Value::F32(0.0), Value::F32(2.5)])
            ),
            "(1, 0, 2.5) m"
        );
        assert_eq!(display(&FieldKind::Bool, &Value::Unit), "not set");
    }
}
