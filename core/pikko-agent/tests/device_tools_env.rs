//! How many tools the on-device model is offered can be measured (Task 39):
//! a debug build offers it every text-loop tool when
//! `PIKKO_TEST_DEVICE_TOOLS=all`, and its own 9 otherwise. Its own test
//! binary, since it sets the process's environment.

use std::sync::Arc;

use pikko_agent::computer::pap::Turn;
use pikko_agent::computer::{OpenAiVisionModel, VisionModel};
use pikko_agent::computer::{device_tool_schemas, text_loop_tool_schemas};
use pikko_agent::model::OpenAiCompatClient;
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// The tool names of the one request `server` got last.
async fn offered(server: &MockServer) -> Vec<String> {
    let reqs = server.received_requests().await.unwrap();
    let body: Value = serde_json::from_slice(&reqs.last().unwrap().body).unwrap();
    body["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["function"]["name"].as_str().unwrap().to_string())
        .collect()
}

fn names(tools: &[Value]) -> Vec<String> {
    tools
        .iter()
        .map(|t| t["function"]["name"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn a_debug_build_can_offer_the_device_model_every_tool() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"choices":[{"message":{
            "role":"assistant","content":null,"tool_calls":[{"id":"c1","type":"function","function":{
            "name":"computer__session__done","arguments":"{\"summary\":\"ok\"}"}}]}}]})))
        .mount(&server)
        .await;
    let m = OpenAiVisionModel::on_device(Arc::new(OpenAiCompatClient::local(
        format!("{}/v1", server.uri()),
        "test/on-device",
    )));
    let turns = [Turn::Outline("[#5] button \"Apply\"".into())];

    // SAFETY: this test binary has only this test, so no other thread
    // reads the environment while it is changed.
    unsafe { std::env::remove_var("PIKKO_TEST_DEVICE_TOOLS") };
    m.next_action_turns("g", &turns, None).await.unwrap();
    assert_eq!(offered(&server).await, names(&device_tool_schemas()));
    assert_eq!(offered(&server).await.len(), 9);

    unsafe { std::env::set_var("PIKKO_TEST_DEVICE_TOOLS", "all") };
    m.next_action_turns("g", &turns, None).await.unwrap();
    assert_eq!(offered(&server).await, names(&text_loop_tool_schemas()));
    m.calibrate("g", true).await.unwrap();
    assert_eq!(
        offered(&server).await,
        names(&text_loop_tool_schemas()),
        "calibration measures the same set"
    );

    // Any other value is the on-device set.
    unsafe { std::env::set_var("PIKKO_TEST_DEVICE_TOOLS", "some") };
    m.next_action_turns("g", &turns, None).await.unwrap();
    assert_eq!(offered(&server).await, names(&device_tool_schemas()));
    unsafe { std::env::remove_var("PIKKO_TEST_DEVICE_TOOLS") };
}
