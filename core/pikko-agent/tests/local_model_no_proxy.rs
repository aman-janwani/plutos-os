//! The on-device model's client ignores proxy settings (Task 38, fix round
//! 1): with "This device only" on, the outline goes to the server on this
//! computer and nowhere else. Its own test binary, since it sets the
//! process's environment.

use std::sync::Arc;

use pikko_agent::computer::pap::Turn;
use pikko_agent::computer::{OpenAiVisionModel, VisionModel};
use pikko_agent::model::OpenAiCompatClient;
use serde_json::json;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn the_local_client_ignores_proxy_settings() {
    let near = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"choices":[{"message":{
            "role":"assistant","content":null,"tool_calls":[{"id":"c1","type":"function","function":{
            "name":"computer__session__done","arguments":"{\"summary\":\"ok\"}"}}]}}]})))
        .mount(&near)
        .await;
    // A proxy that answers everything, so a request through it would
    // succeed and be counted.
    let proxy = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&proxy)
        .await;
    // SAFETY: this test binary has only this test, so no other thread
    // reads the environment while it is changed.
    unsafe {
        for k in ["NO_PROXY", "no_proxy"] {
            std::env::remove_var(k);
        }
        for k in ["HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"] {
            std::env::set_var(k, proxy.uri());
        }
    }
    let m = OpenAiVisionModel::on_device(Arc::new(OpenAiCompatClient::local(
        format!("{}/v1", near.uri()),
        "test/on-device",
    )));
    let turns = [Turn::Outline("[#5] button \"Apply\"".into())];
    m.next_action_turns("g", &turns, None).await.unwrap();
    assert_eq!(near.received_requests().await.unwrap().len(), 1);
    assert!(
        proxy.received_requests().await.unwrap().is_empty(),
        "the request went through the proxy"
    );
}
