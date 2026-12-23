use std::{collections::VecDeque, time::Duration};

use omuvo_agent_core::{InteractionResolution, TimelineUpdate};
use omuvo_protocol::{Id, TurnStatus};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufRead, AsyncWrite, AsyncWriteExt, BufReader, duplex, split},
    sync::mpsc,
    time::{Instant, timeout},
};

use super::{
    Error, Event, Incoming, MAX_FRAME_BYTES, MAX_SERVER_REQUEST_IDS, RequestId, State, Transport,
    oversized_history, read_frame, receive, supervise, write_message,
};
use crate::InteractionResponse;

const TEST_TIMEOUT: Duration = Duration::from_secs(2);

fn pair() -> (
    Transport,
    mpsc::Receiver<Event>,
    impl AsyncBufRead + Unpin,
    impl AsyncWrite + Unpin,
) {
    pair_with_timeout(TEST_TIMEOUT)
}

fn pair_with_timeout(
    request_timeout: Duration,
) -> (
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
        request_timeout,
    ));
    let transport = Transport {
        frames,
        next_id: Default::default(),
        timeout: request_timeout,
    };
    (
        transport,
        receiver,
        BufReader::new(native_input),
        native_output,
    )
}

async fn read(input: &mut (impl AsyncBufRead + Unpin)) -> Value {
    let Incoming::Message(message) = timeout(TEST_TIMEOUT, read_frame(input, &mut Vec::new()))
        .await
        .unwrap()
        .unwrap()
    else {
        panic!("unexpected oversized fixture frame");
    };
    message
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
    let adapter = crate::CodexAdapter {
        transport,
        features: Default::default(),
    };
    let calls = tokio::spawn(async move {
        let cwd = std::env::temp_dir();
        adapter.create(&cwd).await.unwrap();
        adapter.resume("managed", &cwd).await.unwrap();
        adapter.read("managed").await.unwrap();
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
        send(
            &mut output,
            json!({ "id": request["id"], "result": { "thread": { "id": "managed" } } }),
        )
        .await;
    }
    calls.await.unwrap();
}

#[tokio::test]
async fn reads_configured_models_without_claiming_a_historical_turn_model() {
    let (transport, _events, mut input, mut output) = pair();
    let adapter = crate::CodexAdapter {
        transport,
        features: Default::default(),
    };
    let calls = tokio::spawn(async move {
        let cwd = std::env::temp_dir();
        let created = adapter.create(&cwd).await.unwrap().unwrap();
        assert_eq!(created.model.unwrap().as_str(), "configured-new");
        let resumed = adapter.resume("managed", &cwd).await.unwrap().unwrap();
        assert_eq!(resumed.model.unwrap().as_str(), "configured-resumed");
        let history = adapter.read("managed").await.unwrap();
        assert_eq!(
            history.session.model.unwrap().as_str(),
            "configured-persisted"
        );
        assert_eq!(history.turns.len(), 1);
        assert!(history.turns[0].model.is_none());
        let history = adapter.read("managed").await.unwrap();
        assert!(history.session.model.is_none());
    });
    for (method, result) in [
        (
            "thread/start",
            json!({ "thread": { "id": "managed", "model": "stale" }, "model": "configured-new" }),
        ),
        (
            "thread/resume",
            json!({ "thread": { "id": "managed" }, "model": "configured-resumed" }),
        ),
        (
            "thread/read",
            json!({ "thread": {
                "id": "managed", "model": "configured-persisted",
                "turns": [{ "id": "previous", "status": "completed" }]
            } }),
        ),
        (
            "thread/read",
            json!({ "thread": { "id": "managed", "model": "https://example/model" } }),
        ),
    ] {
        let request = read(&mut input).await;
        assert_eq!(request["method"], method);
        send(
            &mut output,
            json!({ "id": request["id"], "result": result }),
        )
        .await;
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
            "method": "thread/closed",
            "params": { "threadId": "example" }
        }),
    )
    .await;
    send(
        &mut output,
        json!({ "id": request["id"], "result": { "thread": { "id": "example" } } }),
    )
    .await;

    let Event::Released { session_id } = events.recv().await.unwrap() else {
        panic!("expected release notification");
    };
    assert_eq!(session_id, "example");
    assert_eq!(
        pending.await.unwrap(),
        Ok(json!({ "thread": { "id": "example" } }))
    );
}

#[tokio::test]
async fn oversized_history_preserves_another_turn_and_the_next_rpc() {
    let (transport, mut events, mut input, mut output) = pair();
    let active = tokio::spawn({
        let transport = transport.clone();
        async move {
            transport
                .request_start(
                    "turn/start",
                    json!({}),
                    "working",
                    &Id::new("public-turn").unwrap(),
                )
                .await
        }
    });
    let start = read(&mut input).await;
    send(
        &mut output,
        json!({ "id": start["id"], "result": { "turn": { "id": "active", "status": "inProgress" } } }),
    )
    .await;
    assert!(
        matches!(events.recv().await, Some(Event::Started { session_id, .. }) if session_id == "working")
    );
    active.await.unwrap().unwrap();

    let oversized = tokio::spawn({
        let transport = transport.clone();
        async move {
            transport
                .request("thread/read", json!({ "threadId": "large" }))
                .await
        }
    });
    let request = read(&mut input).await;
    timeout(TEST_TIMEOUT, async {
        output
            .write_all(br#"{"result":{"thread":{"id":"large","payload":""#)
            .await
            .unwrap();
        for _ in 0..MAX_FRAME_BYTES / 8192 {
            output.write_all(&[b'x'; 8192]).await.unwrap();
        }
        output
            .write_all(format!("\"}}}},\"id\":{}}}\n", request["id"]).as_bytes())
            .await
            .unwrap();
    })
    .await
    .unwrap();
    assert_eq!(oversized.await.unwrap(), Err(Error::HistoryTooLarge));

    send(
        &mut output,
        json!({ "method": "turn/completed", "params": {
            "threadId": "working", "turn": { "id": "active", "status": "completed" }
        }}),
    )
    .await;
    assert!(
        matches!(events.recv().await, Some(Event::Finished { turn, status: TurnStatus::Completed, .. }) if turn.native_id == "active")
    );

    let next = tokio::spawn(async move { transport.request("thread/list", json!({})).await });
    let request = read(&mut input).await;
    send(
        &mut output,
        json!({ "id": request["id"], "result": { "data": [] } }),
    )
    .await;
    assert_eq!(next.await.unwrap(), Ok(json!({ "data": [] })));
}

#[test]
fn oversized_envelopes_must_unambiguously_identify_a_success_response() {
    assert_eq!(oversized_history(br#"{"result":{},"id":5}"#), Ok(5));
    for frame in [
        br#"{"id":5,"id":6,"result":{}}"#.as_slice(),
        br#"{"id":5,"result":{},"method":"turn/completed"}"#,
        br#"{"id":5,"result":{},"error":{}}"#,
        br#"{"id":5,"result":{"thread":}}"#,
        br#"{"id":"5","result":{}}"#,
    ] {
        assert_eq!(oversized_history(frame), Err(()));
    }
    assert_eq!(
        super::reject_oversized_history(&mut State::default(), 5),
        Err(())
    );
}

#[tokio::test]
async fn event_backpressure_keeps_outgoing_frames_live_and_preserves_order() {
    let (transport, mut events, mut input, mut output) = pair();
    const EVENT_COUNT: usize = 32;
    let burst = tokio::spawn(async move {
        for index in 0..EVENT_COUNT {
            send(
                &mut output,
                json!({ "method": "thread/closed", "params": { "threadId": index.to_string() } }),
            )
            .await;
        }
    });
    timeout(TEST_TIMEOUT, async {
        while events.len() < events.max_capacity() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let writer = transport.clone();
    let write = tokio::spawn(async move { writer.send(json!({ "method": "initialized" })).await });
    assert_eq!(read(&mut input).await, json!({ "method": "initialized" }));
    assert_eq!(write.await.unwrap(), Ok(()));
    for index in 0..EVENT_COUNT {
        let event = timeout(TEST_TIMEOUT, events.recv()).await.unwrap();
        assert!(
            matches!(event, Some(Event::Released { session_id }) if session_id == index.to_string())
        );
    }
    burst.await.unwrap();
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

        let Event::InteractionRequested { handle, .. } = events.recv().await.unwrap() else {
            panic!("expected approval request");
        };
        assert_eq!(
            transport
                .respond(&handle, InteractionResponse::Approve)
                .await,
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
            transport
                .respond(&handle, InteractionResponse::Approve)
                .await,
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
            handle: resolved,
            session_id,
            resolution,
        } = events.recv().await.unwrap()
        else {
            panic!("expected native confirmation");
        };
        assert_eq!(resolved, handle);
        assert_eq!(session_id, "example");
        assert_eq!(resolution, InteractionResolution::Responded);
    }
}

#[tokio::test]
async fn withdrawn_native_request_cannot_confirm_an_unwritten_decision() {
    let (transport, mut events, _input, mut output) = pair();
    send(&mut output, json!({
        "id": 11, "method": "item/commandExecution/requestApproval",
        "params": { "threadId": "example", "turnId": "turn-a", "itemId": "item-a", "command": "printf fixture" }
    })).await;
    let Event::InteractionRequested { handle, .. } = events.recv().await.unwrap() else {
        panic!("expected approval")
    };
    send(
        &mut output,
        json!({
            "method": "serverRequest/resolved", "params": { "requestId": 11, "threadId": "example" }
        }),
    )
    .await;
    let Event::InteractionResolved { resolution, .. } = events.recv().await.unwrap() else {
        panic!("expected native withdrawal")
    };
    assert_eq!(resolution, InteractionResolution::Withdrawn);
    assert_eq!(
        transport
            .respond(&handle, InteractionResponse::Approve)
            .await,
        Err(Error::InvalidRequest)
    );
}

#[tokio::test]
async fn duplicate_native_resolution_cannot_settle_a_reused_server_request_id() {
    let (transport, mut events, mut input, mut output) = pair();
    let request = |request_id, turn_id: &str| {
        json!({
            "id": request_id, "method": "item/commandExecution/requestApproval",
            "params": { "threadId": "example", "turnId": turn_id, "itemId": turn_id, "command": "printf fixture" }
        })
    };
    let resolution = |request_id| {
        json!({
            "method": "serverRequest/resolved", "params": { "requestId": request_id, "threadId": "example" }
        })
    };

    send(&mut output, request(7, "turn-a")).await;
    let Event::InteractionRequested { handle, .. } = events.recv().await.unwrap() else {
        panic!("expected initial approval");
    };
    transport
        .respond(&handle, InteractionResponse::Approve)
        .await
        .unwrap();
    assert_eq!(read(&mut input).await["result"]["decision"], "accept");
    send(&mut output, resolution(7)).await;
    assert!(
        matches!(events.recv().await.unwrap(), Event::InteractionResolved {
        handle: resolved, resolution: InteractionResolution::Responded, ..
    } if resolved == handle)
    );

    send(&mut output, request(7, "turn-b")).await;
    let rejected = read(&mut input).await;
    assert_eq!(rejected["id"], 7);
    assert_eq!(rejected["error"]["code"], -32600);
    send(&mut output, resolution(7)).await;
    send(&mut output, request(8, "turn-b")).await;
    let Event::InteractionRequested {
        handle: next, turn, ..
    } = events.recv().await.unwrap()
    else {
        panic!("expected only the new approval");
    };
    assert_eq!(turn.native_id, "turn-b");
    assert_ne!(handle, next);
    assert_eq!(
        transport
            .respond(&handle, InteractionResponse::Approve)
            .await,
        Err(Error::InvalidRequest)
    );
    transport
        .respond(&next, InteractionResponse::Approve)
        .await
        .unwrap();
    assert_eq!(read(&mut input).await["id"], 8);
    send(&mut output, resolution(8)).await;
    assert!(
        matches!(events.recv().await.unwrap(), Event::InteractionResolved {
        handle: resolved, resolution: InteractionResolution::Responded, ..
    } if resolved == next)
    );
    assert!(events.try_recv().is_err());
}

#[tokio::test]
async fn server_request_id_capacity_keeps_the_reuse_fence_closed() {
    let mut state = State {
        seen_server_requests: (0..MAX_SERVER_REQUEST_IDS as i64)
            .map(RequestId::Number)
            .collect(),
        ..State::default()
    };
    let mut events = VecDeque::new();
    let (read_side, mut write_side) = duplex(4096);
    let mut input = BufReader::new(read_side);
    for (request_id, expected_code) in [(7, -32600), (MAX_SERVER_REQUEST_IDS, -32603)] {
        receive(
            &mut write_side,
            &mut events,
            &mut state,
            json!({
                "id": request_id, "method": "item/commandExecution/requestApproval",
                "params": { "threadId": "example", "turnId": "turn", "itemId": "item", "command": "printf fixture" }
            }),
            TEST_TIMEOUT,
        )
        .await
        .unwrap();
        assert_eq!(read(&mut input).await["error"]["code"], expected_code);
    }
    assert_eq!(state.seen_server_requests.len(), MAX_SERVER_REQUEST_IDS);
    assert!(state.interactions.is_empty());
    assert!(events.is_empty());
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
    let Event::InteractionRequested { handle, .. } = events.recv().await.unwrap() else {
        panic!("expected user input request");
    };
    assert_eq!(
        transport
            .respond(&handle, InteractionResponse::Approve)
            .await,
        Err(Error::InvalidRequest)
    );
    assert_eq!(
        transport
            .respond(
                &handle,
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

#[tokio::test]
async fn binds_early_codex_events_to_the_acknowledged_native_turn() {
    let (transport, mut events, mut input, mut output) = pair();
    let public = Id::new("reserved").unwrap();
    let reserved = public.clone();
    let pending = tokio::spawn(async move {
        transport
            .request_start("turn/start", json!({}), "example", &reserved)
            .await
    });
    let request = read(&mut input).await;
    send(
        &mut output,
        json!({
            "method": "turn/completed",
            "params": { "threadId": "example", "turn": { "id": "old", "status": "completed" } }
        }),
    )
    .await;
    send(&mut output, json!({
        "id": 11, "method": "item/commandExecution/requestApproval",
        "params": { "threadId": "example", "turnId": "old", "itemId": "item-old", "command": "printf old" }
    })).await;
    send(&mut output, json!({
        "id": 12, "method": "item/commandExecution/requestApproval",
        "params": { "threadId": "example", "turnId": "new", "itemId": "item-new", "command": "printf new" }
    })).await;
    for (turn, model) in [
        ("old", "stale-model"),
        ("new", "openai/rerouted-model"),
        ("new", "https://example/model"),
    ] {
        send(&mut output, json!({
            "method": "model/rerouted",
            "params": { "threadId": "example", "turnId": turn, "fromModel": "initial", "toModel": model, "reason": "highRiskCyberActivity" }
        })).await;
    }
    assert!(events.try_recv().is_err());
    send(
        &mut output,
        json!({
            "id": request["id"], "result": { "turn": { "id": "new", "status": "inProgress" } }
        }),
    )
    .await;
    assert_eq!(read(&mut input).await["id"], 11);
    pending.await.unwrap().unwrap();
    assert!(
        matches!(events.recv().await.unwrap(), Event::Started { turn, .. }
        if turn.native_id == "new" && turn.public_hint.as_ref() == Some(&public))
    );
    assert!(
        matches!(events.recv().await.unwrap(), Event::InteractionRequested { turn, .. }
        if turn.native_id == "new" && turn.public_hint.as_ref() == Some(&public))
    );
    assert!(
        matches!(events.recv().await.unwrap(), Event::ModelReported { turn, model, .. }
        if turn.native_id == "new" && turn.public_hint.as_ref() == Some(&public) && model.as_str() == "openai/rerouted-model")
    );
    assert!(events.try_recv().is_err());
}

#[tokio::test]
async fn expires_buffered_approvals_when_start_is_unconfirmed() {
    let (transport, mut events, mut input, mut output) =
        pair_with_timeout(Duration::from_millis(100));
    let first_transport = transport.clone();
    let first = tokio::spawn(async move {
        first_transport
            .request_start(
                "turn/start",
                json!({}),
                "example",
                &Id::new("first").unwrap(),
            )
            .await
    });
    let request = read(&mut input).await;
    send(&mut output, json!({
        "id": 11, "method": "item/commandExecution/requestApproval",
        "params": { "threadId": "example", "turnId": "old", "itemId": "old-item", "command": "printf old" }
    })).await;

    assert_eq!(first.await.unwrap(), Err(Error::OutcomeUnknown));
    let rejection = read(&mut input).await;
    assert_eq!(rejection["id"], 11);
    assert_eq!(rejection["error"]["code"], -32601);
    send(
        &mut output,
        json!({
            "id": request["id"], "result": { "turn": { "id": "old", "status": "inProgress" } }
        }),
    )
    .await;

    let second = tokio::spawn(async move {
        transport
            .request_start(
                "turn/start",
                json!({}),
                "example",
                &Id::new("second").unwrap(),
            )
            .await
    });
    let request = read(&mut input).await;
    send(
        &mut output,
        json!({
            "id": request["id"], "result": { "turn": { "id": "new", "status": "inProgress" } }
        }),
    )
    .await;
    second.await.unwrap().unwrap();
    assert!(
        matches!(events.recv().await.unwrap(), Event::Started { turn, .. }
        if turn.native_id == "new" && turn.public_hint.as_ref().is_some_and(|id| id.as_str() == "second"))
    );
    assert!(events.try_recv().is_err());
}

#[tokio::test]
async fn terminal_start_reply_supplies_only_terminal_evidence() {
    let (transport, mut events, mut input, mut output) = pair();
    let pending = tokio::spawn(async move {
        transport
            .request_start(
                "turn/start",
                json!({}),
                "example",
                &Id::new("reserved").unwrap(),
            )
            .await
    });
    let request = read(&mut input).await;
    send(
        &mut output,
        json!({
            "id": request["id"], "result": { "turn": { "id": "terminal", "status": "completed" } }
        }),
    )
    .await;
    pending.await.unwrap().unwrap();
    assert!(
        matches!(events.recv().await.unwrap(), Event::Finished { turn, status: TurnStatus::Completed, .. }
        if turn.native_id == "terminal" && turn.public_hint.as_ref().is_some_and(|id| id.as_str() == "reserved"))
    );
    assert!(events.try_recv().is_err());
}

#[tokio::test]
async fn terminal_evidence_retains_matching_timeline_before_the_reply() {
    let (transport, mut events, mut input, mut output) = pair();
    let pending = tokio::spawn(async move {
        transport
            .request_start(
                "turn/start",
                json!({}),
                "example",
                &Id::new("reserved").unwrap(),
            )
            .await
    });
    let request = read(&mut input).await;
    send(&mut output, json!({
        "method": "item/started",
        "params": { "threadId": "example", "turnId": "new", "item": { "id": "item", "type": "agentMessage", "text": "" } }
    })).await;
    send(&mut output, json!({
        "method": "item/agentMessage/delta",
        "params": { "threadId": "example", "turnId": "old", "itemId": "old-item", "delta": "stale" }
    })).await;
    send(&mut output, json!({
        "method": "item/agentMessage/delta",
        "params": { "threadId": "example", "turnId": "new", "itemId": "item", "delta": "answer" }
    })).await;
    send(&mut output, json!({
        "method": "model/rerouted",
        "params": { "threadId": "example", "turnId": "new", "fromModel": "initial", "toModel": "rerouted", "reason": "highRiskCyberActivity" }
    })).await;
    send(
        &mut output,
        json!({
            "method": "turn/completed",
            "params": { "threadId": "example", "turn": { "id": "new", "status": "completed" } }
        }),
    )
    .await;
    send(&mut output, json!({
        "method": "model/rerouted",
        "params": { "threadId": "example", "turnId": "new", "fromModel": "initial", "toModel": "late", "reason": "highRiskCyberActivity" }
    })).await;
    send(
        &mut output,
        json!({
            "id": request["id"], "result": { "turn": { "id": "new", "status": "inProgress" } }
        }),
    )
    .await;
    pending.await.unwrap().unwrap();
    let Event::FinishedWithTimeline {
        turn,
        status: TurnStatus::Completed,
        updates,
        ..
    } = events.recv().await.unwrap()
    else {
        panic!("expected terminal evidence with timeline updates");
    };
    assert_eq!(turn.native_id, "new");
    assert_eq!(turn.public_hint, Some(Id::new("reserved").unwrap()));
    assert!(
        matches!(updates.as_slice(), [TimelineUpdate::Item(item), TimelineUpdate::Text { item: key, text }, TimelineUpdate::Model(model)]
        if key == &item.key && text == "answer" && model.as_str() == "rerouted")
    );
    assert!(events.try_recv().is_err());
}
