//! Writes changed JSON with its keys in the order a file had them. `serde_json` sorts the keys of
//! what it reads, so a file people read and compare would come back with every line moved. Its
//! feature that keeps the order would change that of all that `ns` prints and logs, too.

use anyhow::Result;
use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::ser::{Serialize, SerializeMap, SerializeSeq, Serializer};
use serde_json::Value;

/// The keys of some JSON, as they stand in its text.
enum Order {
    Scalar,
    List(Vec<Order>),
    Object(Vec<(String, Order)>),
}

impl<'de> Deserialize<'de> for Order {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Order, D::Error> {
        from.deserialize_any(OrderVisitor)
    }
}

struct OrderVisitor;

impl<'de> Visitor<'de> for OrderVisitor {
    type Value = Order;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("JSON")
    }

    fn visit_unit<E>(self) -> Result<Order, E> {
        Ok(Order::Scalar)
    }

    fn visit_bool<E>(self, _: bool) -> Result<Order, E> {
        Ok(Order::Scalar)
    }

    fn visit_i64<E>(self, _: i64) -> Result<Order, E> {
        Ok(Order::Scalar)
    }

    fn visit_u64<E>(self, _: u64) -> Result<Order, E> {
        Ok(Order::Scalar)
    }

    fn visit_f64<E>(self, _: f64) -> Result<Order, E> {
        Ok(Order::Scalar)
    }

    fn visit_str<E>(self, _: &str) -> Result<Order, E> {
        Ok(Order::Scalar)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut from: A) -> Result<Order, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = from.next_element()? {
            items.push(item);
        }
        Ok(Order::List(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut from: A) -> Result<Order, A::Error> {
        let mut entries: Vec<(String, Order)> = Vec::new();
        while let Some((key, order)) = from.next_entry()? {
            // Of a key that is there twice, the last one counts.
            entries.retain(|(had, _)| *had != key);
            entries.push((key, order));
        }
        Ok(Order::Object(entries))
    }
}

/// `value`, to be written in the order of `was`: what stood in its place, and the order of that.
struct Ordered<'a> {
    value: &'a Value,
    was: Option<(&'a Value, &'a Order)>,
}

impl Serialize for Ordered<'_> {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        match (self.value, self.was) {
            (Value::Object(new), Some((Value::Object(old), Order::Object(order)))) => {
                let mut map = to.serialize_map(Some(new.len()))?;
                for (key, order) in order {
                    if let Some(value) = new.get(key) {
                        let was = old.get(key).map(|old| (old, order));
                        map.serialize_entry(key, &Ordered { value, was })?;
                    }
                }
                for (key, value) in new.iter().filter(|(key, _)| !old.contains_key(*key)) {
                    map.serialize_entry(key, value)?;
                }
                map.end()
            }
            (Value::Array(new), Some((Value::Array(old), Order::List(order)))) => {
                let mut list = to.serialize_seq(Some(new.len()))?;
                for (at, value) in new.iter().enumerate() {
                    // One that moved is found by what it holds, one that changed by its place.
                    let from = old.iter().position(|old| old == value).unwrap_or(at);
                    let was = old.get(from).zip(order.get(from));
                    list.serialize_element(&Ordered { value, was })?;
                }
                list.end()
            }
            (value, _) => value.serialize(to),
        }
    }
}

/// `value` as indented JSON with each key where `text`, the JSON it was made from, has it. A key
/// that is new comes after those.
pub(super) fn write(value: &Value, text: &str) -> Result<String> {
    let (old, order): (Value, Order) = (serde_json::from_str(text)?, serde_json::from_str(text)?);
    let ordered = Ordered {
        value,
        was: Some((&old, &order)),
    };
    Ok(serde_json::to_string_pretty(&ordered)? + "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_stay_in_place_when_values_around_them_change_move_or_go() {
        let text =
            r#"{"z": 1, "b": [{"y": 1, "x": -1.5}, {"n": null, "m": true}], "gone": 0, "z": 2}"#;
        let mut value: Value = serde_json::from_str(text).unwrap();
        value["a"] = "new".into();
        value.as_object_mut().unwrap().remove("gone");
        value["b"].as_array_mut().unwrap().swap(0, 1);
        let compact: String = write(&value, text).unwrap().split_whitespace().collect();
        assert_eq!(
            compact,
            r#"{"b":[{"n":null,"m":true},{"y":1,"x":-1.5}],"z":2,"a":"new"}"#
        );
        value["b"][0]["m"] = false.into();
        let compact: String = write(&value, text).unwrap().split_whitespace().collect();
        assert!(compact.contains(r#"{"m":false,"n":null}"#), "{compact}");
        value["b"].as_array_mut().unwrap().swap(0, 1);
        let compact: String = write(&value, text).unwrap().split_whitespace().collect();
        assert!(compact.contains(r#"{"n":null,"m":false}"#), "{compact}");
    }
}
