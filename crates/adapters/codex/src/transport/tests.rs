use std::time::Duration;

use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufRead, AsyncWrite, BufReader, duplex, split},
    sync::mpsc,
    time::{Instant, timeout},
};

use super::{Error, Event, RequestId, Transport, read_frame, supervise, write_message};
use crate::InteractionResponse;

const TEST_TIMEOUT: Duration = Duration::from_secs(2);

fn pair() -> (
    Transport,
    mpsc::Receiver<Event>,
    impl AsyncBufRead + Unpin,
    impl AsyncWrite + Unpin,
) {
    let (adapter, native) = duplex(4096);
    let (input, output) = split(adapter);
    let (native_input, native_output) = split(native);
    let (frames, incoming) = mpsc::channel(8);
    let (events, receiver) = mpsc::channel(8);
    tokio::spawn(supervise(
        output,
        BufReader::new(input),
        incoming,
        events,
        TEST_TIMEOUT,
    ));
    let transport = Transport {
        frames,
        next_id: Default::default(),
        timeout: TEST_TIMEOUT,
    };
    (
        transport,
        receiver,
        BufReader::new(native_input),
        native_output,
    )
}

async fn read(input: &mut (impl AsyncBufRead + Unpin)) -> Value {
    timeout(TEST_TIMEOUT, read_frame(input, &mut Vec::new()))
        .await
        .unwrap()
        .unwrap()
}

async fn send(output: &mut (impl AsyncWrite + Unpin), message: Value) {
    assert_eq!(
        write_message(output, &message, Instant::now() + TEST_TIMEOUT).await,
        Ok(true)
    );
}

#[tokio::test]
async fn sets_zero_unload_delay_on_managed_threads() {
    let (transport, _events, mut input, mut output) = pair();
    let adapter = crate::CodexAdapter { transport };
    let calls = tokio::spawn(async move {
        let cwd = std::env::temp_dir();
        adapter.create(&cwd).await.unwrap();
        adapter.resume("managed", &cwd).await.unwrap();
        adapter.read("managed", true).await.unwrap();
    });
    for method in ["thread/start", "thread/resume", "thread/read"] {
        let request = read(&mut input).await;
        assert_eq!(request["method"], method);
        if method == "thread/read" {
            assert!(request["params"].get("config").is_none());
        } else {
            assert_eq!(
                request["params"]["config"],
                json!({ "thread_unload_delay_secs": 0 })
            );
        }
        send(&mut output, json!({ "id": request["id"], "result": {} })).await;
    }
    calls.await.unwrap();
}

#[tokio::test]
async fn matches_native_responses_and_preserves_thread_events() {
    let (transport, mut events, mut input, mut output) = pair();
    let pending = tokio::spawn(async move {
        transport
            .request(
                "thread/read",
                json!({ "threadId": "example", "includeTurns": true }),
            )
            .await
    });
    let request = read(&mut input).await;
    assert_eq!(request["method"], "thread/read");
    assert_eq!(request["params"]["includeTurns"], true);

    send(
        &mut output,
        json!({
            "method": "turn/started",
            "params": { "threadId": "example", "turn": { "id": "turn-a" } }
        }),
    )
    .await;
    send(
        &mut output,
        json!({ "id": request["id"], "result": { "thread": { "id": "example" } } }),
    )
    .await;

    let Event::Notification { method, params } = events.recv().await.unwrap() else {
        panic!("expected turn notification");
    };
    assert_eq!(method, "turn/started");
    assert_eq!(params["turn"]["id"], "turn-a");
    assert_eq!(
        pending.await.unwrap(),
        Ok(json!({ "thread": { "id": "example" } }))
    );
}

#[tokio::test]
async fn preserves_request_id_type_and_waits_for_native_resolution() {
    let (transport, mut events, mut input, mut output) = pair();
    for raw_id in [json!(7), json!("7")] {
        send(
            &mut output,
            json!({
                "id": raw_id,
                "method": "item/commandExecution/requestApproval",
                "params": { "threadId": "example", "turnId": "turn-a", "itemId": "item-a",
                    "command": "printf hello", "availableDecisions": ["accept", "decline"] }
            }),
        )
        .await;

        let Event::Request { id, .. } = events.recv().await.unwrap() else {
            panic!("expected approval request");
        };
        assert_eq!(id, RequestId::parse(&raw_id).unwrap());
        assert_eq!(
            transport.respond(&id, InteractionResponse::Approve).await,
            Ok(())
        );
        assert_eq!(
            read(&mut input).await,
            json!({ "id": raw_id, "result": { "decision": "accept" } })
        );
        assert!(matches!(
            events.try_recv(),
            Err(mpsc::error::TryRecvError::Empty)
        ));
        assert_eq!(
            transport.respond(&id, InteractionResponse::Approve).await,
            Err(Error::InvalidRequest)
        );

        send(
            &mut output,
            json!({
                "method": "serverRequest/resolved",
                "params": { "requestId": raw_id, "threadId": "example" }
            }),
        )
        .await;
        let Event::InteractionResolved {
            id: resolved,
            thread_id,
            response_written,
        } = events.recv().await.unwrap()
        else {
            panic!("expected native confirmation");
        };
        assert_eq!(resolved, id);
        assert_eq!(thread_id, "example");
        assert!(response_written);
    }
}

#[tokio::test]
async fn withdrawn_native_request_cannot_confirm_an_unwritten_decision() {
    let (transport, mut events, _input, mut output) = pair();
    send(&mut output, json!({
        "id": 11, "method": "item/commandExecution/requestApproval",
        "params": { "threadId": "example", "turnId": "turn-a", "itemId": "item-a", "command": "printf fixture" }
    })).await;
    let Event::Request { id, .. } = events.recv().await.unwrap() else {
        panic!("expected approval")
    };
    send(
        &mut output,
        json!({
            "method": "serverRequest/resolved", "params": { "requestId": 11, "threadId": "example" }
        }),
    )
    .await;
    let Event::InteractionResolved {
        response_written, ..
    } = events.recv().await.unwrap()
    else {
        panic!("expected native withdrawal")
    };
    assert!(!response_written);
    assert_eq!(
        transport.respond(&id, InteractionResponse::Approve).await,
        Err(Error::InvalidRequest)
    );
}

#[tokio::test]
async fn answers_user_input_and_declines_unsupported_requests() {
    let (transport, mut events, mut input, mut output) = pair();
    send(&mut output, json!({
        "id": 3, "method": "item/permissions/requestApproval", "params": { "threadId": "example" }
    })).await;
    let response = read(&mut input).await;
    assert_eq!(response["id"], 3);
    assert_eq!(response["error"]["code"], -32601);

    send(
        &mut output,
        json!({
            "id": 4, "method": "item/tool/requestUserInput", "params": {
                "threadId": "example", "turnId": "turn-a", "itemId": "item-a",
                "questions": [{ "id": "editor", "question": "Which editor?" }]
            }
        }),
    )
    .await;
    let Event::Request { id, .. } = events.recv().await.unwrap() else {
        panic!("expected user input request");
    };
    assert_eq!(
        transport.respond(&id, InteractionResponse::Approve).await,
        Err(Error::InvalidRequest)
    );
    assert_eq!(
        transport
            .respond(
                &id,
                InteractionResponse::Answers(
                    [("editor".to_owned(), vec!["vim".to_owned()])].into()
                )
            )
            .await,
        Ok(())
    );
    assert_eq!(
        read(&mut input).await,
        json!({
            "id": 4, "result": { "answers": { "editor": { "answers": ["vim"] } } }
        })
    );
}

#[tokio::test]
async fn reports_uncertain_outcome_if_native_disconnects_after_dispatch() {
    let (transport, _events, mut input, output) = pair();
    let pending = tokio::spawn(async move { transport.request("turn/start", json!({})).await });
    assert_eq!(read(&mut input).await["method"], "turn/start");
    drop(input);
    drop(output);
    assert_eq!(pending.await.unwrap(), Err(Error::OutcomeUnknown));
}
