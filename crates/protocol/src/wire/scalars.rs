use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, de};

use super::MAX_SAFE_INTEGER;

macro_rules! string_type {
    ($name:ident, $predicate:expr, $($schema:tt)*) => {
        #[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, JsonSchema)]
        #[serde(transparent)]
        pub struct $name(#[schemars($($schema)*)] String);

        impl $name {
            pub fn new(value: impl Into<String>) -> Result<Self, &'static str> {
                let value = value.into();
                if ($predicate)(&value) { Ok(Self(value)) } else { Err(concat!("invalid ", stringify!($name))) }
            }

            pub fn as_str(&self) -> &str { &self.0 }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                Self::new(String::deserialize(deserializer)?).map_err(de::Error::custom)
            }
        }
    };
}

string_type!(Id, |value: &str| !value.is_empty(), length(min = 1));
string_type!(
    Prompt,
    |value: &str| !value.trim().is_empty(),
    regex(
        pattern =
            r"[^\u0009-\u000d\u0020\u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]"
    )
);
string_type!(
    Sequence,
    |value: &str| (value == "0"
        || (!value.starts_with('0') && value.bytes().all(|byte| byte.is_ascii_digit())))
        && value.parse::<u64>().is_ok(),
    regex(pattern = r"^(0|[1-9][0-9]{0,19})$")
);
string_type!(
    UtcTimestamp,
    valid_utc_timestamp,
    regex(
        pattern = r"^[0-9]{4}-(0[1-9]|1[0-2])-(0[1-9]|[12][0-9]|3[01])T([01][0-9]|2[0-3]):[0-5][0-9]:[0-5][0-9]\.[0-9]{3}Z$"
    )
);

fn valid_utc_timestamp(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 24 {
        return false;
    }
    for (index, byte) in bytes.iter().copied().enumerate() {
        let valid = match index {
            4 | 7 => byte == b'-',
            10 => byte == b'T',
            13 | 16 => byte == b':',
            19 => byte == b'.',
            23 => byte == b'Z',
            _ => byte.is_ascii_digit(),
        };
        if !valid {
            return false;
        }
    }
    let year: u16 = value[..4].parse().expect("four digits fit in u16");
    let month: u8 = value[5..7].parse().expect("two digits fit in u8");
    let day: u8 = value[8..10].parse().expect("two digits fit in u8");
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year.is_multiple_of(400) || (year.is_multiple_of(4) && !year.is_multiple_of(100)) => {
            29
        }
        2 => 28,
        _ => return false,
    };
    (1..=max_day).contains(&day)
        && &value[11..13] < "24"
        && &value[14..16] < "60"
        && &value[17..19] < "60"
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(transparent)]
pub struct PositiveSafeInteger(#[schemars(range(min = 1, max = 9_007_199_254_740_991u64))] u64);

impl PositiveSafeInteger {
    pub fn new(value: u64) -> Option<Self> {
        (1..=MAX_SAFE_INTEGER)
            .contains(&value)
            .then_some(Self(value))
    }
    pub fn get(self) -> u64 {
        self.0
    }
}

impl<'de> Deserialize<'de> for PositiveSafeInteger {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::new(u64::deserialize(deserializer)?)
            .ok_or_else(|| de::Error::custom("expected positive safe integer"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(transparent)]
pub struct SafeInteger(
    #[schemars(range(min = -9_007_199_254_740_991i64, max = 9_007_199_254_740_991i64))] i64,
);

impl SafeInteger {
    pub fn new(value: i64) -> Option<Self> {
        (value.unsigned_abs() <= MAX_SAFE_INTEGER).then_some(Self(value))
    }
    pub fn get(self) -> i64 {
        self.0
    }
}

impl<'de> Deserialize<'de> for SafeInteger {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::new(i64::deserialize(deserializer)?)
            .ok_or_else(|| de::Error::custom("expected safe integer"))
    }
}
