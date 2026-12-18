//! What a guest's `get` on a storage bucket reads for each answer the hub's storage route gives.
#![cfg(test)]

use et_rest_client::Client;
use et_rest_client::mock::MockServerExt as _;
use et_ws_wasi_runner::bindings::wasi::keyvalue::store::Error;
use et_ws_wasi_runner::host::wasi_keyvalue::bucket_get;
use et_ws_wasi_runner::keyvalue::Bucket;
use httpmock::MockServer;

/// The bucket of the agent the mock hub answers for.
fn bucket() -> Bucket {
    Bucket::Storage {
        agent_id: "agent".to_owned(),
    }
}

#[test_log::test(tokio::test)]
async fn a_key_the_hub_has_no_file_for_is_absent() {
    let server = MockServer::start_async().await;
    let mock = server.get_file(|when, then| {
        let _when = when.agent_id("agent");
        let _then = then.not_found();
    });

    let value = bucket_get(&Client::new(&server.base_url()), &bucket(), "missing.txt").await;

    assert!(matches!(value, Ok(None)));
    mock.assert_async().await;
}

#[test_log::test(tokio::test)]
async fn a_key_the_hub_refuses_is_an_error_rather_than_absent() {
    let server = MockServer::start_async().await;
    let mock = server.get_file(|when, then| {
        let _when = when.agent_id("agent");
        let _then = then.bad_request();
    });

    let value = bucket_get(&Client::new(&server.base_url()), &bucket(), "nul.txt").await;

    assert!(matches!(value, Err(Error::Other(_))));
    mock.assert_async().await;
}
