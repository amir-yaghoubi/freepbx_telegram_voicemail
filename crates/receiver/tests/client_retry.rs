use common::Payload;
use httpmock::prelude::*;

// Pull module code in via a path include so the integration test can call it.
#[path = "../src/client.rs"]
mod client;
#[path = "../src/config.rs"]
mod config;

fn sample() -> Payload {
    Payload {
        routing_key: "ext1001@localhost".into(),
        subject: "s".into(),
        text: "t".into(),
        datetime: "2026-06-26T11:39:00Z".into(),
        audio: None,
    }
}

#[test]
fn posts_with_bearer_and_succeeds() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(POST)
            .path("/ingest")
            .header("authorization", "Bearer secret");
        then.status(200);
    });

    let s = config::SenderSettings {
        url: server.url("/ingest"),
        token: "secret".into(),
        tls_ca_cert: None,
        tls_insecure: false,
    };
    let r = config::RetrySettings {
        attempts: 3,
        backoff_ms: 1,
        spool_dir: "/tmp".into(),
    };
    let c = client::build(&s).unwrap();

    assert!(client::send_with_retry(&c, &s, &r, &sample()));
    m.assert();
}

#[test]
fn retries_then_fails_when_server_errors() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(POST).path("/ingest");
        then.status(500);
    });

    let s = config::SenderSettings {
        url: server.url("/ingest"),
        token: "secret".into(),
        tls_ca_cert: None,
        tls_insecure: false,
    };
    let r = config::RetrySettings {
        attempts: 3,
        backoff_ms: 1,
        spool_dir: "/tmp".into(),
    };
    let c = client::build(&s).unwrap();

    assert!(!client::send_with_retry(&c, &s, &r, &sample()));
    assert_eq!(m.hits(), 3);
}
