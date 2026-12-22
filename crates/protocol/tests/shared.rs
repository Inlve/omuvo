use omuvo_protocol::decode_message;
use serde::Deserialize;
use serde_json::Value;

const EXAMPLES: &str = include_str!("../../../packages/contracts/v1/fixtures/examples.json");
const BOUNDARIES: &str = include_str!("../../../packages/contracts/v1/fixtures/boundaries.json");

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Fixture {
    name: String,
    valid: bool,
    wire: Option<String>,
    hex: Option<String>,
    pad_to_bytes: Option<usize>,
    code: Option<String>,
}

#[test]
fn shared_wire_fixtures_round_trip_or_reject() {
    for corpus in [EXAMPLES, BOUNDARIES] {
        let fixtures: Vec<Fixture> = serde_json::from_str(corpus).expect("well-formed corpus");
        for fixture in fixtures {
            let mut bytes = match (fixture.wire, fixture.hex) {
                (Some(wire), None) => wire.into_bytes(),
                (None, Some(hex)) => (0..hex.len())
                    .step_by(2)
                    .map(|index| u8::from_str_radix(&hex[index..index + 2], 16).expect("hex byte"))
                    .collect(),
                _ => panic!("{} needs one wire representation", fixture.name),
            };
            if let Some(size) = fixture.pad_to_bytes {
                assert!(size >= bytes.len(), "{}", fixture.name);
                bytes.resize(size, b' ');
            }
            let decoded = decode_message(&bytes);
            if fixture.valid {
                let message = decoded.unwrap_or_else(|error| panic!("{}: {error}", fixture.name));
                let expected: Value = serde_json::from_slice(&bytes).expect("valid JSON");
                let encoded = serde_json::to_vec(&message).expect("serializable message");
                assert_eq!(
                    serde_json::from_slice::<Value>(&encoded).expect("valid encoded JSON"),
                    expected,
                    "{}",
                    fixture.name
                );
                assert_eq!(
                    decode_message(&encoded).expect("valid encoded message"),
                    message,
                    "{}",
                    fixture.name
                );
            } else {
                let error = decoded.expect_err(&fixture.name);
                assert_eq!(
                    error.to_string(),
                    fixture.code.expect("stable error code"),
                    "{}",
                    fixture.name
                );
            }
        }
    }
}
