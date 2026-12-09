//! Unit tests of the error type: Docker's statuses and bollard's errors become stable kinds that keep Docker's own words
//! (`cargo test --lib --no-default-features`, Luau embedded). From the legacy crate's own tests.

use neoc_module::mlua_ir;

use super::*;

fn of(status_code: u16, message: &str) -> DockerError {
    DockerError::from(Error::DockerResponseServerError {
        status_code,
        message: message.to_owned(),
    })
}

#[test]
fn a_docker_status_maps_to_its_kind_and_keeps_dockers_message() {
    let not_found = of(404, "No such container: web");
    assert_eq!(
        (not_found.kind(), not_found.to_string().as_str()),
        ("not_found", "No such container: web")
    );
    assert_eq!(of(409, "name in use").kind(), "conflict");
    assert_eq!(of(400, "bad parameter").kind(), "invalid_input");
    assert_eq!(
        of(500, "boom"),
        DockerError::Api {
            reason: "boom".to_owned(),
            status: Some(500)
        }
    );
    assert_eq!(of(500, "boom").to_string(), "boom (status 500)");
    assert_eq!(of(503, "").to_string(), "Docker answered with status 503");
    let in_a_stream = DockerError::from(Error::DockerStreamError {
        error: "pull access denied".to_owned(),
    });
    assert_eq!(
        in_a_stream,
        DockerError::Api {
            reason: "pull access denied".to_owned(),
            status: None
        }
    );
    assert_eq!(in_a_stream.to_string(), "pull access denied");
}

#[test]
fn a_missing_socket_is_a_connect_error_that_names_the_path() {
    let error = DockerError::from(Error::SocketNotFoundError("/nowhere/docker.sock".into()));
    assert_eq!(error.kind(), "connect");
    assert!(error.to_string().contains("/nowhere/docker.sock"));
    assert_eq!(
        DockerError::from(Error::RequestTimeoutError),
        DockerError::TimedOut
    );
}

/// What bollard cannot decode, what cannot be sent and anything else are told apart, each with its causes on one line.
#[test]
fn what_bollard_could_not_do_is_bad_response_invalid_input_or_other() {
    let undecodable = serde_json::from_str::<serde_json::Value>("{").unwrap_err();
    let bad = DockerError::from(Error::JsonSerdeError { err: undecodable });
    assert_eq!(bad.kind(), "bad_response");
    let refused = DockerError::from(Error::UnsupportedURISchemeError {
        uri: "gopher://x".to_owned(),
    });
    assert_eq!(refused.kind(), "invalid_input");
    let other = DockerError::from(Error::NoHomePathError);
    assert_eq!(other.kind(), "other");
}

/// The kinds are the contract: snake_case, and a script reads the variant's own fields beside them.
#[test]
fn an_error_is_a_typed_table() {
    let lua = neoc_module::testing::lua();
    let api = mlua_ir::error_value(&of(500, "boom"), &lua, "bollard.Client:ping").unwrap();
    lua.globals().set("api", api).unwrap();
    let large = DockerError::TooLarge { limit: 64 };
    lua.globals()
        .set(
            "large",
            mlua_ir::error_value(&large, &lua, "bollard.Client:exec").unwrap(),
        )
        .unwrap();
    let (kind, reason, status, text, limit): (String, String, u16, String, u64) = lua
        .load("return api.kind, api.reason, api.status, tostring(api), large.limit")
        .eval()
        .unwrap();
    assert_eq!(
        (kind.as_str(), reason.as_str(), status, limit),
        ("api", "boom", 500, 64)
    );
    assert_eq!(text, "bollard.Client:ping: api: boom (status 500)");
}
