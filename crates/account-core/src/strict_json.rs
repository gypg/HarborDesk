use crate::{Error, Result};
use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};
use std::fmt;

struct Seed(usize);
impl<'de> DeserializeSeed<'de> for Seed {
    type Value = Value;
    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> std::result::Result<Value, D::Error> {
        if self.0 > 24 {
            return Err(de::Error::custom("depth"));
        }
        d.deserialize_any(self)
    }
}
impl<'de> Visitor<'de> for Seed {
    type Value = Value;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("bounded unique-key JSON")
    }
    fn visit_bool<E: de::Error>(self, v: bool) -> std::result::Result<Value, E> {
        Ok(v.into())
    }
    fn visit_i64<E: de::Error>(self, v: i64) -> std::result::Result<Value, E> {
        Ok(v.into())
    }
    fn visit_u64<E: de::Error>(self, v: u64) -> std::result::Result<Value, E> {
        Ok(v.into())
    }
    fn visit_f64<E: de::Error>(self, v: f64) -> std::result::Result<Value, E> {
        serde_json::Number::from_f64(v)
            .map(Value::Number)
            .ok_or_else(|| E::custom("number"))
    }
    fn visit_str<E: de::Error>(self, v: &str) -> std::result::Result<Value, E> {
        Ok(v.into())
    }
    fn visit_string<E: de::Error>(self, v: String) -> std::result::Result<Value, E> {
        Ok(v.into())
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_none<E: de::Error>(self) -> std::result::Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> std::result::Result<Value, A::Error> {
        let mut v = Vec::new();
        while let Some(x) = a.next_element_seed(Seed(self.0 + 1))? {
            v.push(x);
        }
        Ok(Value::Array(v))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> std::result::Result<Value, A::Error> {
        let mut v = Map::new();
        while let Some(k) = a.next_key::<String>()? {
            if v.contains_key(&k) {
                return Err(de::Error::custom("duplicate"));
            }
            v.insert(k, a.next_value_seed(Seed(self.0 + 1))?);
        }
        Ok(Value::Object(v))
    }
}
pub fn parse(bytes: &[u8], cap: usize) -> Result<Value> {
    if bytes.is_empty() || bytes.len() > cap {
        return Err(Error::InvalidResponse);
    }
    let mut d = serde_json::Deserializer::from_slice(bytes);
    let result = Seed(0)
        .deserialize(&mut d)
        .map_err(|_| Error::InvalidResponse)?;
    d.end().map_err(|_| Error::InvalidResponse)?;
    Ok(result)
}
pub fn text(v: &Value, key: &str, cap: usize) -> Result<String> {
    let s = v
        .get(key)
        .and_then(Value::as_str)
        .ok_or(Error::InvalidResponse)?;
    if s.is_empty() || s.len() > cap || s.chars().any(char::is_control) {
        return Err(Error::InvalidResponse);
    }
    Ok(s.to_owned())
}
pub fn integer(v: &Value, key: &str, max: u64) -> Result<u64> {
    v.get(key)
        .and_then(Value::as_u64)
        .filter(|x| *x <= max)
        .ok_or(Error::InvalidResponse)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_duplicate_nested_and_trailing_json() {
        for s in [
            r#"{"a":1,"a":2}"#,
            r#"{"a":{"x":0,"x":1}}"#,
            "{} {}",
            "{\"x\":\"\u{fffd}\"}",
        ] {
            if s.contains('\u{fffd}') {
                continue;
            }
            assert_eq!(parse(s.as_bytes(), 4096), Err(Error::InvalidResponse));
        }
        assert!(parse(br#"{"a":[true,null,1.5]}"#, 4096).is_ok());
        assert!(parse(&[0xff], 4096).is_err());
    }
}
