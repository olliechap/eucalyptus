//! Plain JSON for the records that cross a child's stdout (MCP-23): each record type reads and
//! writes itself with `serde_json` values, field by field, so this crate needs no derive crate
//! (PR 2 layering addendum, L1: its only new dependencies are `serde_json` and `getrandom`).

use serde_json::Value;

/// A value that crosses as JSON.
pub trait Wire: Sized {
    fn to_json(&self) -> Value;
    /// `None` when `value` is not one.
    fn from_json(value: &Value) -> Option<Self>;
}

macro_rules! wire_number {
    ($($t:ty => $as:ident),*) => {$(
        impl Wire for $t {
            fn to_json(&self) -> Value {
                Value::from(*self)
            }
            fn from_json(value: &Value) -> Option<Self> {
                value.$as().and_then(|v| <$t>::try_from(v).ok())
            }
        }
    )*};
}

wire_number!(u64 => as_u64, u32 => as_u64, usize => as_u64, i64 => as_i64);

impl Wire for f64 {
    fn to_json(&self) -> Value {
        Value::from(*self)
    }
    fn from_json(value: &Value) -> Option<Self> {
        value.as_f64()
    }
}

impl Wire for f32 {
    fn to_json(&self) -> Value {
        Value::from(*self)
    }
    fn from_json(value: &Value) -> Option<Self> {
        value.as_f64().map(|v| v as f32)
    }
}

impl Wire for bool {
    fn to_json(&self) -> Value {
        Value::from(*self)
    }
    fn from_json(value: &Value) -> Option<Self> {
        value.as_bool()
    }
}

impl Wire for String {
    fn to_json(&self) -> Value {
        Value::from(self.as_str())
    }
    fn from_json(value: &Value) -> Option<Self> {
        value.as_str().map(str::to_string)
    }
}

impl<T: Wire> Wire for Option<T> {
    fn to_json(&self) -> Value {
        self.as_ref().map_or(Value::Null, Wire::to_json)
    }
    fn from_json(value: &Value) -> Option<Self> {
        if value.is_null() {
            Some(None)
        } else {
            T::from_json(value).map(Some)
        }
    }
}

impl<T: Wire> Wire for Vec<T> {
    fn to_json(&self) -> Value {
        Value::Array(self.iter().map(Wire::to_json).collect())
    }
    fn from_json(value: &Value) -> Option<Self> {
        value.as_array()?.iter().map(T::from_json).collect()
    }
}

impl<A: Wire, B: Wire> Wire for (A, B) {
    fn to_json(&self) -> Value {
        Value::Array(vec![self.0.to_json(), self.1.to_json()])
    }
    fn from_json(value: &Value) -> Option<Self> {
        match value.as_array()?.as_slice() {
            [a, b] => Some((A::from_json(a)?, B::from_json(b)?)),
            _ => None,
        }
    }
}

impl<T: Wire + Copy + Default, const N: usize> Wire for [T; N] {
    fn to_json(&self) -> Value {
        Value::Array(self.iter().map(Wire::to_json).collect())
    }
    fn from_json(value: &Value) -> Option<Self> {
        let items = value.as_array()?;
        if items.len() != N {
            return None;
        }
        let mut out = [T::default(); N];
        for (slot, item) in out.iter_mut().zip(items) {
            *slot = T::from_json(item)?;
        }
        Some(out)
    }
}

/// A record struct whose fields are all [`Wire`]: it derives `Clone`, `Debug`, `Default` and
/// `PartialEq`, and crosses as a JSON object with one key per field.
macro_rules! wire_struct {
    (
        $(#[$meta:meta])*
        pub struct $name:ident {
            $( $(#[$fmeta:meta])* pub $field:ident : $ty:ty ),* $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Debug, Default, PartialEq)]
        pub struct $name {
            $( $(#[$fmeta])* pub $field: $ty ),*
        }

        impl $crate::wire::Wire for $name {
            fn to_json(&self) -> serde_json::Value {
                let mut map = serde_json::Map::new();
                $( map.insert(stringify!($field).into(), $crate::wire::Wire::to_json(&self.$field)); )*
                serde_json::Value::Object(map)
            }
            fn from_json(value: &serde_json::Value) -> Option<Self> {
                Some(Self {
                    $( $field: <$ty as $crate::wire::Wire>::from_json(value.get(stringify!($field))?)? ),*
                })
            }
        }
    };
}

pub(crate) use wire_struct;

#[cfg(test)]
mod tests {
    use super::*;

    wire_struct! {
        /// A test record.
        pub struct Sample {
            pub a: u64,
            /// A field with a doc.
            pub b: Option<f32>,
            pub c: Vec<(u32, u64)>,
            pub d: [i64; 3],
            pub e: String,
            pub f: bool,
        }
    }

    #[test]
    fn a_record_reads_back_and_a_missing_field_is_refused() {
        let sample = Sample {
            a: 7,
            b: Some(0.5),
            c: vec![(1, 2), (3, 4)],
            d: [-1, 0, 1],
            e: "x".into(),
            f: true,
        };
        let json = sample.to_json();
        assert_eq!(Sample::from_json(&json), Some(sample));
        let mut cut = json;
        cut.as_object_mut().unwrap().remove("a");
        assert_eq!(Sample::from_json(&cut), None);
    }
}
