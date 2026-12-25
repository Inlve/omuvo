use std::fmt;

use serde::{
    Deserialize, Deserializer,
    de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor},
};
use serde_json::{Map, Number, Value};

use super::{
    MAX_CONTROL_DEPTH, MAX_CONTROL_MESSAGE_BYTES, MAX_SAFE_INTEGER,
    types::{ErrorCode, Message},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeError {
    InvalidRequest,
    ResourceExhausted,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidRequest => "invalid_request",
            Self::ResourceExhausted => "resource_exhausted",
        })
    }
}

impl std::error::Error for DecodeError {}

impl DecodeError {
    pub const fn code(self) -> ErrorCode {
        match self {
            Self::InvalidRequest => ErrorCode::InvalidRequest,
            Self::ResourceExhausted => ErrorCode::ResourceExhausted,
        }
    }
}

pub fn decode_message(bytes: &[u8]) -> Result<Message, DecodeError> {
    decode_message_with_limit(bytes, MAX_CONTROL_MESSAGE_BYTES)
}

pub fn decode_message_with_limit(bytes: &[u8], max_bytes: usize) -> Result<Message, DecodeError> {
    if bytes.len() > max_bytes {
        return Err(DecodeError::ResourceExhausted);
    }
    let mut parser = serde_json::Deserializer::from_slice(bytes);
    let value = StrictValue(0)
        .deserialize(&mut parser)
        .map_err(|_| DecodeError::InvalidRequest)?;
    parser.end().map_err(|_| DecodeError::InvalidRequest)?;
    let message = Message::deserialize(&value).map_err(|_| DecodeError::InvalidRequest)?;
    let canonical = serde_json::to_value(&message).map_err(|_| DecodeError::InvalidRequest)?;
    if value != canonical || !message.valid_shape() {
        return Err(DecodeError::InvalidRequest);
    }
    Ok(message)
}

struct StrictValue(usize);

impl<'de> DeserializeSeed<'de> for StrictValue {
    type Value = Value;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Value, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for StrictValue {
    type Value = Value;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("an unambiguous JSON value")
    }

    fn visit_bool<E: de::Error>(self, value: bool) -> Result<Value, E> {
        Ok(Value::Bool(value))
    }
    fn visit_str<E: de::Error>(self, value: &str) -> Result<Value, E> {
        Ok(Value::String(value.into()))
    }
    fn visit_string<E: de::Error>(self, value: String) -> Result<Value, E> {
        Ok(Value::String(value))
    }
    fn visit_unit<E: de::Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Value, E> {
        if value.unsigned_abs() > MAX_SAFE_INTEGER {
            return Err(E::custom("unsafe integer"));
        }
        Ok(Value::Number(Number::from(value)))
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Value, E> {
        if value > MAX_SAFE_INTEGER {
            return Err(E::custom("unsafe integer"));
        }
        Ok(Value::Number(Number::from(value)))
    }

    fn visit_f64<E: de::Error>(self, _: f64) -> Result<Value, E> {
        Err(E::custom("v1 numbers must use safe integer literals"))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut sequence: A) -> Result<Value, A::Error> {
        if self.0 >= MAX_CONTROL_DEPTH {
            return Err(de::Error::custom("excessive nesting"));
        }
        let mut values = Vec::new();
        while let Some(value) = sequence.next_element_seed(Self(self.0 + 1))? {
            values.push(value);
        }
        Ok(Value::Array(values))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        if self.0 >= MAX_CONTROL_DEPTH {
            return Err(de::Error::custom("excessive nesting"));
        }
        let mut entries = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if entries.contains_key(&key) {
                return Err(de::Error::custom("duplicate member"));
            }
            entries.insert(key, map.next_value_seed(Self(self.0 + 1))?);
        }
        Ok(Value::Object(entries))
    }
}
