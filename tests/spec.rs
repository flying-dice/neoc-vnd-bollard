//! The executable spec: the Gherkin features in `features/`, plus the standard ones neoc-module-spec ships (require,
//! types, performance), run against the built module as a black box by the neoc module kit (`neoc-kit spec`).
//!
//! Every call a scenario makes goes to a fake Docker daemon this file starts for the scenario (`support/daemon.rs`:
//! 127.0.0.1, a free port, answering Docker's endpoints with canned bodies in Docker's own wire shapes and keeping every
//! request it saw), or to a loopback port nothing listens on, or one that accepts and never answers. Nothing here reaches
//! a real Docker daemon, a socket of the machine or the network.

use std::process::Output;
use std::time::{Duration, Instant};

use cucumber::gherkin::Step;
use cucumber::{then, when};
use neoc_module_spec::Spec;

#[path = "support/daemon.rs"]
mod daemon;
use daemon::{Fake, Seen};

/// What a scenario holds: its own fake daemon (made when the first script needs it), the last script it ran and the
/// request its steps are judging.
#[derive(Default)]
struct Scenario {
    fake: Option<Fake>,
    output: Option<Output>,
    request: Option<Seen>,
}

impl Scenario {
    fn fake(&mut self) -> &Fake {
        self.fake.get_or_insert_with(daemon::start)
    }
}

/// Runs `code` with `bollard` bound to the module and `{daemon}`, `{closed}` and `{silent}` replaced: the scenario's fake
/// daemon as a host (`tcp://127.0.0.1:<port>`), a loopback port nothing listens on, and one whose server accepts and
/// never answers.
fn run_code(world: &mut Spec, code: &str) {
    let scenario = world.state::<Scenario>();
    let mut code = code.to_owned();
    if code.contains("{daemon}") {
        code = code.replace("{daemon}", &scenario.fake().host);
    }
    if code.contains("{closed}") {
        code = code.replace("{closed}", &daemon::closed_host());
    }
    if code.contains("{silent}") {
        let host = scenario.fake().silent();
        code = code.replace("{silent}", &host);
    }
    let script = format!("local bollard = require(\"bollard\")\n{code}\n");
    scenario.output = Some(neoc_module_spec::run_script(&script));
}

#[when(regex = r"^I run: (.+)$")]
fn run_line(world: &mut Spec, code: String) {
    run_code(world, &code);
}

#[when(regex = r"^I run:$")]
fn run_block(world: &mut Spec, step: &Step) {
    let code = step
        .docstring
        .clone()
        .expect("the step has a script in a doc string");
    run_code(world, &code);
}

#[then(regex = r"^the script succeeds$")]
fn succeeds(world: &mut Spec) {
    let output = world
        .state::<Scenario>()
        .output
        .take()
        .expect("a When step ran a script");
    assert!(
        output.status.success(),
        "the script failed:\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[then(regex = r"^the script fails mentioning (.+)$")]
fn fails_mentioning(world: &mut Spec, words: String) {
    let output = world
        .state::<Scenario>()
        .output
        .take()
        .expect("a When step ran a script");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "the script ran: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(
        stderr.contains(&words),
        "{stderr:?} does not mention {words:?}"
    );
}

// ---------------------------------------------------------------- what the daemon saw

/// The requests the daemon saw, without the version negotiation, as `METHOD path` with the API version's prefix
/// (`/v1.44`) taken off.
fn seen(world: &mut Spec) -> Vec<Seen> {
    let scenario = world.state::<Scenario>();
    scenario.fake().daemon.requests()
}

fn path_of(request: &Seen) -> String {
    let path = request.target.split('?').next().unwrap_or_default();
    path.strip_prefix("/v")
        .filter(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
        .and_then(|rest| rest.find('/').map(|slash| rest[slash..].to_owned()))
        .unwrap_or_else(|| path.to_owned())
}

#[then(regex = r"^the daemon received (GET|POST|PUT|DELETE) (\S+)$")]
fn received(world: &mut Spec, method: String, path: String) {
    let all = seen(world);
    let found: Vec<Seen> = all
        .iter()
        .filter(|r| r.method == method && path_of(r) == path)
        .cloned()
        .collect();
    assert!(
        !found.is_empty(),
        "no {method} {path} among {:?}",
        all.iter().map(|r| &r.target).collect::<Vec<_>>()
    );
    world.state::<Scenario>().request = found.into_iter().next_back();
}

#[then(regex = r"^the daemon received no request$")]
fn received_nothing(world: &mut Spec) {
    let all = seen(world);
    assert!(all.is_empty(), "a refused call reached the daemon: {all:?}");
}

#[then(regex = r"^the daemon was asked for its version (\d+) times?$")]
fn asked_version(world: &mut Spec, times: usize) {
    let scenario = world.state::<Scenario>();
    let asked = scenario
        .fake()
        .daemon
        .seen
        .lock()
        .iter()
        .filter(|r| path_of(r) == "/version")
        .count();
    assert_eq!(asked, times);
}

fn query(world: &mut Spec) -> Vec<(String, String)> {
    let request = world
        .state::<Scenario>()
        .request
        .clone()
        .expect("a step named the request");
    let query = request
        .target
        .split_once('?')
        .map_or("", |(_, query)| query);
    url::form_urlencoded::parse(query.as_bytes())
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect()
}

#[then(regex = r"^that request's query has (\S+)=(.*)$")]
fn query_has(world: &mut Spec, key: String, value: String) {
    let pairs = query(world);
    let got = pairs
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v.clone());
    assert_eq!(got.as_deref(), Some(value.as_str()), "query {pairs:?}");
}

#[then(regex = r"^that request's query has no (\S+)$")]
fn query_has_no(world: &mut Spec, key: String) {
    let pairs = query(world);
    assert!(pairs.iter().all(|(k, _)| *k != key), "query {pairs:?}");
}

#[then(regex = r"^that request's query has (\S+) as the JSON (.+)$")]
fn query_has_json(world: &mut Spec, key: String, json: String) {
    let pairs = query(world);
    let got = pairs
        .iter()
        .find(|(k, _)| *k == key)
        .unwrap_or_else(|| panic!("no {key} in {pairs:?}"))
        .1
        .clone();
    let got: serde_json::Value =
        serde_json::from_str(&got).unwrap_or_else(|e| panic!("{got} is not JSON: {e}"));
    let want: serde_json::Value = serde_json::from_str(&json).expect("the expected JSON parses");
    assert_eq!(got, want);
}

#[then(regex = r"^that request's body is the JSON (.+)$")]
fn body_is_json(world: &mut Spec, json: String) {
    let request = world
        .state::<Scenario>()
        .request
        .clone()
        .expect("a step named the request");
    let got: serde_json::Value = serde_json::from_str(&request.body)
        .unwrap_or_else(|e| panic!("{:?} is not JSON: {e}", request.body));
    let want: serde_json::Value = serde_json::from_str(&json).expect("the expected JSON parses");
    assert_eq!(got, want);
}

#[then(regex = r#"^that request's body is the text "(.*)"$"#)]
fn body_is_text(world: &mut Spec, text: String) {
    let request = world
        .state::<Scenario>()
        .request
        .clone()
        .expect("a step named the request");
    assert_eq!(request.body, text);
}

#[then(regex = r"^the daemon sees what the script wrote to the container's input: (.+)$")]
fn saw_input(world: &mut Spec, text: String) {
    let scenario = world.state::<Scenario>();
    let daemon = scenario.fake().daemon.clone();
    wait("the container's input", || !daemon.inputs.lock().is_empty());
    let inputs = daemon.inputs.lock().clone();
    assert_eq!(inputs, vec![text.into_bytes()]);
}

#[then(regex = r"^the daemon sees the stream the script made close$")]
fn saw_close(world: &mut Spec) {
    let scenario = world.state::<Scenario>();
    let daemon = scenario.fake().daemon.clone();
    wait("the stream to close", || {
        daemon.open_streams() == 0 && !daemon.streams.lock().is_empty()
    });
}

/// Wait until `condition` holds: what a script did reaches the daemon a moment later.
fn wait(what: &str, condition: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_secs(10);
    while !condition() {
        assert!(Instant::now() < until, "gave up waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn main() {
    neoc_module_spec::run(env!("CARGO_MANIFEST_DIR"));
}
