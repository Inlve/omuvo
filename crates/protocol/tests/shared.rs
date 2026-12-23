use omuvo_protocol::{
    MAX_HISTORY_PAGE_BYTES, MAX_HISTORY_PAGE_ITEMS, MAX_PROMPT_BYTES, decode_message,
};
use serde::Deserialize;
use serde_json::{Value, json};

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

#[test]
fn history_pages_enforce_item_and_utf8_budgets() {
    let mut item = json!({
        "kind": "assistant", "itemId": "item", "turnId": "turn",
        "status": "completed", "truncated": false, "text": ""
    });
    let mut response = json!({
        "kind": "response", "requestId": "page", "result": {
            "sessionId": "s", "beforeItemId": "anchor",
            "timeline": { "earlier": "none", "items": [] }
        }
    });
    for count in [MAX_HISTORY_PAGE_ITEMS, MAX_HISTORY_PAGE_ITEMS + 1] {
        let items = (0..count).map(|index| {
            item["itemId"] = json!(format!("item-{index}"));
            item.clone()
        });
        response["result"]["timeline"]["items"] = Value::Array(items.collect());
        let bytes = serde_json::to_vec(&response).unwrap();
        assert_eq!(
            decode_message(&bytes).is_ok(),
            count <= MAX_HISTORY_PAGE_ITEMS
        );
    }
    let room = MAX_HISTORY_PAGE_BYTES - serde_json::to_vec(&[&item]).unwrap().len();
    let at_limit = "终".repeat(room / 3) + &"x".repeat(room % 3);
    for (text, valid) in [(at_limit.clone(), true), (at_limit + "x", false)] {
        item["text"] = json!(text);
        response["result"]["timeline"]["items"] = json!([item]);
        let bytes = serde_json::to_vec(&response).unwrap();
        assert_eq!(decode_message(&bytes).is_ok(), valid);
    }
}

#[test]
fn continue_after_unknown_enforces_utf8_prompt_budget() {
    let text = "字".repeat(MAX_PROMPT_BYTES / 3) + &"x".repeat(MAX_PROMPT_BYTES % 3);
    for (prompt, valid) in [(text.clone(), true), (text + "x", false)] {
        let request = json!({
            "kind": "request", "requestId": "request", "operationId": "continue",
            "method": "Turn.continueAfterUnknown", "params": {
                "sessionId": "session", "previousTurnId": "old-turn", "expectedRevision": "rev-1",
                "text": prompt
            }
        });
        assert_eq!(
            decode_message(&serde_json::to_vec(&request).unwrap()).is_ok(),
            valid
        );
    }
}
