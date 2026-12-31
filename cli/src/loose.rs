//! Reads JSON that may not be what `ns` expects, for another program or another version of `ns`
//! wrote it: a field that holds something else counts as missing, and stops nothing.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

/// `None` when `raw` is not a JSON object.
pub fn parse<T: DeserializeOwned>(raw: impl AsRef<[u8]>) -> Option<T> {
    // By way of a `Value`, a key that is there twice counts once.
    object_read(serde_json::from_slice(raw.as_ref()).ok()?)
}

/// `None` when `value` is no object: a type would also be read from a list, by position.
pub fn object_read<T: DeserializeOwned>(value: Value) -> Option<T> {
    if value.is_object() {
        serde_json::from_value(value).ok()
    } else {
        None
    }
}

pub fn plain<'de, D: Deserializer<'de>, T: DeserializeOwned>(
    from: D,
) -> Result<Option<T>, D::Error> {
    Ok(serde_json::from_value(Value::deserialize(from)?).ok())
}

pub fn object<'de, D: Deserializer<'de>, T: DeserializeOwned>(
    from: D,
) -> Result<Option<T>, D::Error> {
    Ok(object_read(Value::deserialize(from)?))
}

pub fn objects<'de, D, T>(from: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned + Default,
{
    Ok(match Value::deserialize(from)? {
        Value::Array(items) => objects_read(items),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Object(_) => {
            Vec::new()
        }
    })
}

/// What is no object still takes its place, as one that says nothing.
pub fn objects_read<T: DeserializeOwned + Default>(items: Vec<Value>) -> Vec<T> {
    let read = |item| object_read(item).unwrap_or_default();
    items.into_iter().map(read).collect()
}

/// The texts of a list, without what is none. `None` when it is no list.
pub fn texts<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Vec<String>>, D::Error> {
    let items: Option<Vec<Value>> = plain(from)?;
    Ok(items.map(|items| {
        items
            .into_iter()
            .filter_map(|item| serde_json::from_value(item).ok())
            .collect()
    }))
}

/// A field that says something by being there, whatever it holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Field<T> {
    #[default]
    Missing,
    /// It holds something else than a `T`, such as `null`.
    Other,
    Read(T),
}

impl<T> Field<T> {
    pub fn is_there(&self) -> bool {
        match self {
            Field::Missing => false,
            Field::Other | Field::Read(_) => true,
        }
    }

    pub fn read(&self) -> Option<&T> {
        match self {
            Field::Read(value) => Some(value),
            Field::Missing | Field::Other => None,
        }
    }
}

impl Field<String> {
    pub fn text(&self) -> Option<&str> {
        self.read().map(String::as_str)
    }
}

/// Needs `#[serde(default)]` to be `Missing`.
impl<'de, T: DeserializeOwned> Deserialize<'de> for Field<T> {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Field<T>, D::Error> {
        Ok(plain(from)?.map_or(Field::Other, Field::Read))
    }
}

#[cfg(test)]
pub fn lines<T: DeserializeOwned>(values: &[Value]) -> Vec<T> {
    values.iter().cloned().filter_map(object_read).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Deserialize, Debug, Default, PartialEq)]
    #[serde(default)]
    struct Line {
        name: Field<String>,
        #[serde(deserialize_with = "texts")]
        areas: Option<Vec<String>>,
    }

    fn line(raw: &str) -> Line {
        parse(raw).unwrap()
    }

    #[test]
    fn a_field_that_is_there_is_told_from_one_that_is_missing() {
        assert_eq!(line("{}").name, Field::Missing);
        assert_eq!(line(r#"{"name":null}"#).name, Field::Other);
        assert_eq!(line(r#"{"name":7}"#).name, Field::Other);
        assert_eq!(line(r#"{"name":"a"}"#).name, Field::Read("a".into()));
        assert!(line(r#"{"name":null}"#).name.is_there() && !line("{}").name.is_there());
    }

    #[test]
    fn a_list_keeps_its_texts_and_one_that_is_no_list_is_missing() {
        assert_eq!(
            line(r#"{"areas":["a",7,"b"]}"#).areas,
            Some(vec!["a".to_string(), "b".to_string()])
        );
        assert_eq!(line(r#"{"areas":[]}"#).areas, Some(Vec::new()));
        assert_eq!(line(r#"{"areas":"a"}"#).areas, None);
        assert_eq!(line(r#"{"areas":null}"#).areas, None);
    }
}
