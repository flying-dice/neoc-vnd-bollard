//! Unit tests of the module (`cargo test --lib --no-default-features`, Luau embedded) against a fake Docker API in this
//! process (`tests/support/daemon.rs`): no test here needs a Docker daemon. The fake answers the endpoints the module
//! calls with canned bodies in Docker's shapes and keeps every request it saw, so a test can hold the module to what it
//! sent. They live beside the code, not in it, so that coverage measures the module, not its tests. These are the
//! legacy crate's own tests, run against the native module: a call blocks the script, so a test runs it on its own
//! thread and the daemon answers from threads of its own. (The legacy crate's two tests against a real daemon changed
//! the host's Docker: the README keeps their script as something to run by hand, and no test here touches a daemon.)
//! `neoc_module::module!` adds the declarations and doc-example tests.

use std::time::{Duration, Instant};

use bytes::Bytes;
use neoc_module::mlua::prelude::*;
use serde_json::{Value as Json, json};
use tokio::sync::mpsc;

#[path = "../tests/support/daemon.rs"]
mod daemon;
use daemon::{Seen, frame};

/// A Luau state with the module as the global `bollard`.
fn lua() -> Lua {
    let lua = neoc_module::testing::lua();
    lua.globals()
        .set("bollard", crate::bollard(&lua).unwrap())
        .unwrap();
    lua
}

/// Run `script` with `host` as its argument.
fn run<R: FromLuaMulti>(host: &str, script: &str) -> R {
    run_in(&lua(), host, script)
}

fn run_in<R: FromLuaMulti>(lua: &Lua, host: &str, script: &str) -> R {
    lua.load(script)
        .call(host)
        .unwrap_or_else(|e| panic!("the script failed: {e}"))
}

/// Run `script`, which returns the `(value, err)` of a failed call: the error's kind, its reason and its text.
fn error_of(host: &str, script: &str) -> (String, String, String) {
    let wrapped = format!(
        r#"
        local value, err = (function(...) {script} end)(...)
        assert(value == nil, "the call succeeded")
        return err.kind, err.reason or "", tostring(err)
        "#
    );
    run(host, &wrapped)
}

/// Wait until `condition` holds (the daemon's side of something a script did, which it sees a moment later).
fn eventually(what: &str, condition: impl Fn() -> bool) {
    let until = Instant::now() + TIMEOUT;
    while !condition() {
        assert!(Instant::now() < until, "gave up waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

const TIMEOUT: Duration = Duration::from_secs(10);

// ---------------------------------------------------------------------------
// requests and answers
// ---------------------------------------------------------------------------

#[test]
fn a_list_is_dockers_own_tables_and_the_options_are_its_query() {
    let fake = daemon::start();
    let (daemon, host) = (fake.daemon.clone(), fake.host.clone());
    let (names, project, count, state): (String, String, i64, String) = run(
        &host,
        r#"
        local docker = assert(bollard.connect({ host = ... }))
        local list = assert(docker:list_containers({
            all = true,
            limit = 5,
            filters = { label = { "com.docker.compose.project=blog" }, status = { "running" } },
        }))
        -- what Docker did not send is nil, not a null
        assert(list[2].Status == nil and list[1].Ports == nil)
        return list[1].Names[1] .. "," .. list[2].Names[1], list[1].Labels["com.docker.compose.project"], #list,
            list[2].State
        "#,
    );
    assert_eq!(
        (names.as_str(), project.as_str(), count, state.as_str()),
        ("/web,/db", "blog", 2, "exited")
    );

    let seen = daemon.request_to("/containers/json");
    assert_eq!(seen.method, "GET");
    assert!(seen.target.contains("all=true"), "{}", seen.target);
    assert!(seen.target.contains("limit=5"), "{}", seen.target);
    let filters =
        url::form_urlencoded::parse(seen.target.split_once('?').expect("query").1.as_bytes())
            .find(|(key, _)| key == "filters")
            .expect("filters")
            .1
            .into_owned();
    let filters: Json = serde_json::from_str(&filters).expect("filters are JSON");
    assert_eq!(
        filters,
        json!({ "label": ["com.docker.compose.project=blog"], "status": ["running"] })
    );
}

#[test]
fn a_client_asks_the_daemon_for_its_version_once() {
    let fake = daemon::start();
    let (daemon, host) = (fake.daemon.clone(), fake.host.clone());
    let (): () = run(
        &host,
        r#"
        local docker = assert(bollard.connect({ host = ... }))
        assert(docker:ping() == true)
        assert(docker:list_images())
        assert(assert(docker:version()).ApiVersion == "1.44")
        "#,
    );
    let versions = daemon
        .seen
        .lock()
        .iter()
        .filter(|seen| seen.target.ends_with("/version"))
        .count();
    // one to negotiate, one for the script's own `version()`
    assert_eq!(versions, 2);
}

#[test]
fn create_sends_dockers_body_and_the_name_beside_it() {
    let fake = daemon::start();
    let (daemon, host) = (fake.daemon.clone(), fake.host.clone());
    let id: String = run(
        &host,
        r#"
        local docker = assert(bollard.connect({ host = ... }))
        local made = assert(docker:create_container({
            Image = "nginx:1.27",
            Env = { "A=1" },
            Cmd = {},
            Labels = { app = "web" },
            HostConfig = {
                Memory = 64 * 1024 * 1024,
                Binds = { "/srv/www:/usr/share/nginx/html:ro" },
                PortBindings = { ["80/tcp"] = { { HostPort = "8088" } } },
                RestartPolicy = { Name = "unless-stopped" },
            },
        }, { name = "web" }))
        return made.Id
        "#,
    );
    assert_eq!(id, "ccc333");

    let seen = daemon.request_to("/containers/create");
    assert_eq!(seen.method, "POST");
    assert!(seen.target.contains("name=web"), "{}", seen.target);
    let body: Json = serde_json::from_str(&seen.body).expect("a JSON body");
    assert_eq!(body["Image"], "nginx:1.27");
    assert_eq!(body["Env"], json!(["A=1"]));
    assert_eq!(body["Labels"], json!({ "app": "web" }));
    assert_eq!(body["HostConfig"]["Memory"], json!(67_108_864));
    assert_eq!(
        body["HostConfig"]["PortBindings"]["80/tcp"][0]["HostPort"],
        "8088"
    );
    assert_eq!(
        body["HostConfig"]["RestartPolicy"]["Name"],
        "unless-stopped"
    );
    assert!(
        body.get("name").is_none(),
        "the call's own `name` is not Docker's"
    );
    // the field is a list, so an empty table is an empty list (it is not left out)
    assert_eq!(body["Cmd"], json!([]));
}

#[test]
fn the_lifecycle_calls_send_their_options() {
    let fake = daemon::start();
    let (daemon, host) = (fake.daemon.clone(), fake.host.clone());
    let (): () = run(
        &host,
        r#"
        local docker = assert(bollard.connect({ host = ... }))
        assert(docker:start_container("web") == true)
        assert(docker:stop_container("web", { timeout = 5 }))
        assert(docker:restart_container("web", { signal = "SIGINT" }))
        assert(docker:kill_container("web", { signal = "SIGHUP" }))
        assert(docker:rename_container("web", "web-old"))
        assert(docker:remove_container("web", { force = true, volumes = true }))
        assert(docker:remove_network("backend"))
        assert(assert(docker:list_images())[1].RepoTags[1] == "nginx:1.27")
        assert(assert(docker:remove_image("nginx:1.27"))[1].Untagged == "nginx:1.27")
        assert(assert(docker:create_network({ Name = "backend", Driver = "bridge" })).Id == "n2")
        "#,
    );
    assert!(
        daemon
            .request_to("/containers/web/stop")
            .target
            .contains("t=5")
    );
    assert!(
        daemon
            .request_to("/containers/web/restart")
            .target
            .contains("signal=SIGINT")
    );
    assert!(
        daemon
            .request_to("/containers/web/kill")
            .target
            .contains("signal=SIGHUP")
    );
    assert!(
        daemon
            .request_to("/containers/web/rename")
            .target
            .contains("name=web-old")
    );
    let removed = daemon.request_to("/containers/web");
    assert_eq!(removed.method, "DELETE");
    assert!(removed.target.contains("force=true") && removed.target.contains("v=true"));
    let network: Json =
        serde_json::from_str(&daemon.request_to("/networks/create").body).expect("JSON");
    assert_eq!(network["Name"], "backend");
    assert_eq!(network["Driver"], "bridge");
}

#[test]
fn inspect_is_a_table_with_nil_for_null_and_nil_for_no_such_container() {
    let fake = daemon::start();
    let host = fake.host.clone();
    let (image, app, health, missing, err): (String, String, LuaValue, LuaValue, LuaValue) = run(
        &host,
        r#"
        local docker = assert(bollard.connect({ host = ... }))
        local web = assert(docker:inspect_container("web"))
        assert(web.Id == "aaa111" and web.State.Running == true and web.State.Status == "running")
        local ghost, err = docker:inspect_container("ghost")
        return web.Config.Image, web.Config.Labels.app, web.State.Health, ghost, err
        "#,
    );
    assert_eq!((image.as_str(), app.as_str()), ("nginx:1.27", "web"));
    assert!(health.is_nil(), "a JSON null is nil, got {health:?}");
    assert!(
        missing.is_nil() && err.is_nil(),
        "no such container is (nil, nil)"
    );
}

#[test]
fn the_daemon_a_containers_use_the_volumes_and_the_networks_are_read() {
    let fake = daemon::start();
    let (daemon, host) = (fake.daemon.clone(), fake.host.clone());
    let (): () = run(
        &host,
        r#"
        local docker = assert(bollard.connect({ host = ... }))
        local info = assert(docker:info())
        assert(info.Containers == 2 and info.ServerVersion == "25.0.3" and info.Images == nil)

        local stats = assert(docker:stats("web"))
        assert(stats.name == "/web" and stats.memory_stats.usage == 1024 and stats.memory_stats.limit == 4096)
        local none, no_stats = docker:stats("ghost")
        assert(none == nil and no_stats.kind == "api" and no_stats.op == "bollard.Client:stats")

        local listed = assert(docker:list_volumes({ filters = { label = { "app=web" } } }))
        assert(#listed.Volumes == 1 and #listed.Warnings == 0)
        local volume = listed.Volumes[1]
        assert(volume.Name == "data" and volume.Driver == "local" and volume.Scope == "local")
        assert(volume.Mountpoint == "/var/lib/docker/volumes/data/_data")
        -- a date is the text Docker sent
        assert(volume.CreatedAt == "2024-05-01T10:00:00Z", volume.CreatedAt)
        assert(next(volume.Labels) == nil and next(volume.Options) == nil and volume.UsageData == nil)
        assert(#assert(docker:list_volumes()).Volumes == 1)

        local made = assert(docker:create_volume({ Name = "data", Driver = "local", Labels = { app = "web" } }))
        assert(made.Name == "data" and made.CreatedAt == "2024-05-01T10:00:00Z")

        local networks = assert(docker:list_networks({ filters = { driver = { "bridge" } } }))
        assert(#networks == 1 and networks[1].Name == "bridge" and networks[1].Id == "n1")
        assert(networks[1].Created == nil)
        "#,
    );
    let stats = daemon.request_to("/containers/web/stats");
    assert!(
        stats.target.contains("stream=false") && stats.target.contains("one-shot=true"),
        "{}",
        stats.target
    );
    let filters_of = |target: &str| -> Option<Json> {
        let query = target.split_once('?')?.1;
        let (_, filters) =
            url::form_urlencoded::parse(query.as_bytes()).find(|(key, _)| key == "filters")?;
        serde_json::from_str(&filters).ok()
    };
    let volumes: Vec<Seen> = daemon
        .requests()
        .into_iter()
        .filter(|seen| seen.target.split('?').next() == Some("/volumes"))
        .collect();
    assert_eq!(volumes.len(), 2, "{volumes:?}");
    assert_eq!(
        filters_of(&volumes[0].target),
        Some(json!({ "label": ["app=web"] }))
    );
    assert_eq!(
        filters_of(&daemon.request_to("/networks").target),
        Some(json!({ "driver": ["bridge"] }))
    );
    let created: Json =
        serde_json::from_str(&daemon.request_to("/volumes/create").body).expect("JSON");
    assert_eq!(
        created,
        json!({ "Name": "data", "Driver": "local", "Labels": { "app": "web" } })
    );
}

#[test]
fn a_prune_sends_its_filters_and_answers_what_went_and_the_space_freed() {
    let fake = daemon::start();
    let (daemon, host) = (fake.daemon.clone(), fake.host.clone());
    let (): () = run(
        &host,
        r#"
        local docker = assert(bollard.connect({ host = ... }))
        local images = assert(docker:prune_images())
        assert(images.SpaceReclaimed == 2000 and images.ImagesDeleted[1].Deleted == "sha256:222")
        local volumes = assert(docker:prune_volumes({ filters = { all = { "true" } } }))
        assert(volumes.SpaceReclaimed == 4096 and volumes.VolumesDeleted[1] == "old")
        "#,
    );
    let images = daemon.request_to("/images/prune");
    assert_eq!(images.method, "POST");
    assert!(!images.target.contains("filters"), "{}", images.target);
    let volumes = daemon.request_to("/volumes/prune");
    assert_eq!(volumes.method, "POST");
    let (_, filters) =
        url::form_urlencoded::parse(volumes.target.split_once('?').expect("query").1.as_bytes())
            .find(|(key, _)| key == "filters")
            .expect("filters");
    assert_eq!(
        serde_json::from_str::<Json>(&filters).expect("JSON"),
        json!({ "all": ["true"] })
    );
}

// ---------------------------------------------------------------------------
// errors
// ---------------------------------------------------------------------------

#[test]
fn dockers_refusals_keep_its_message_under_a_stable_kind() {
    let fake = daemon::start();
    let host = fake.host.clone();
    let (not_found, conflict, in_use, kinds): (String, String, String, String) = run(
        &host,
        r#"
        local docker = assert(bollard.connect({ host = ... }))
        local _, not_found = docker:start_container("ghost")
        local _, conflict = docker:remove_container("web")
        local _, in_use = docker:remove_volume("data")
        local _, taken = docker:rename_container("web", "taken")
        assert(taken.kind == "conflict", tostring(taken))
        local _, other = docker:pause_container("web")
        assert(other.kind == "api" and other.status == 500, tostring(other))
        -- the message is Docker's sentence, and so is the reason
        for _, err in { not_found, conflict, in_use } do
            assert(err.message == err.reason and err.message ~= "")
        end
        assert(not_found.op == "bollard.Client:start_container")
        return tostring(not_found), tostring(conflict), tostring(in_use),
            table.concat({ not_found.kind, conflict.kind, in_use.kind }, ",")
        "#,
    );
    assert_eq!(
        not_found,
        "bollard.Client:start_container: not_found: No such container: ghost"
    );
    assert_eq!(
        conflict,
        "bollard.Client:remove_container: conflict: cannot remove container \"/web\": container is running"
    );
    assert_eq!(
        in_use,
        "bollard.Client:remove_volume: conflict: volume is in use"
    );
    assert_eq!(kinds, "not_found,conflict,conflict");
}

#[test]
fn a_host_with_no_daemon_is_a_connect_error() {
    // a port nothing listens on: bound, read, and closed again
    let closed = daemon::closed_host();
    let (kind, reason, text) = error_of(
        &closed,
        r#"
        local docker = assert(bollard.connect({ host = ... }))
        return docker:list_containers()
        "#,
    );
    assert_eq!(kind, "connect");
    assert!(
        reason.starts_with("the Docker daemon could not be reached"),
        "{reason}"
    );
    assert!(
        text.starts_with("bollard.Client:list_containers: connect: the Docker daemon"),
        "{text}"
    );

    // a socket that is not there (where there are sockets: bollard has no `unix://` on Windows)
    let connect = r#"return bollard.connect({ host = ... })"#;
    let (kind, reason, text) = error_of("unix:///nowhere/at/all/docker.sock", connect);
    if cfg!(unix) {
        assert_eq!(kind, "connect");
        assert!(
            reason.starts_with("there is no Docker socket at"),
            "{reason}"
        );
        assert!(reason.contains("/nowhere/at/all/docker.sock"), "{reason}");
        assert!(
            text.starts_with("bollard.connect: connect: there is no Docker socket at"),
            "{text}"
        );
        // a bare path is a socket path
        assert_eq!(error_of("/nowhere/docker.sock", connect).0, "connect");
    } else {
        assert_eq!(kind, "invalid_input", "{text}");
    }
}

#[test]
fn a_daemon_that_does_not_answer_times_out() {
    // accepts and never answers
    let fake = daemon::start();
    let host = fake.silent();
    let (kind, _, text) = error_of(
        &host,
        r#"
        local docker = assert(bollard.connect({ host = ..., timeout = 0.2 }))
        return docker:ping()
        "#,
    );
    assert_eq!(kind, "timed_out");
    assert_eq!(
        text,
        "bollard.Client:ping: timed_out: the Docker daemon did not answer in time"
    );
    drop(fake);
}

#[test]
fn what_cannot_be_sent_is_refused_before_anything_is_sent() {
    let fake = daemon::start();
    let (daemon, host) = (fake.daemon.clone(), fake.host.clone());
    let refused: Vec<String> = run(
        &host,
        r#"
        local bollard = bollard
        local docker = assert(bollard.connect({ host = ... }))
        local refused = {}
        -- a wrong argument is raised with its place; what only the call can tell is its `invalid_input`
        local function refuse(call)
            local ok, value, err = pcall(call)
            if ok then
                assert(value == nil, "accepted")
                assert(err.kind == "invalid_input", tostring(err))
                table.insert(refused, tostring(err))
            else
                assert(tostring(value):find("bollard.", 1, true), tostring(value))
                table.insert(refused, tostring(value))
            end
        end
        refuse(function() return docker:start_container("../images/json") end)
        refuse(function() return docker:start_container("") end)
        refuse(function() return docker:stop_container("web?size=1") end)
        refuse(function() return docker:list_containers({ al = true }) end)
        refuse(function() return docker:list_containers({ all = "yes" }) end)
        refuse(function() return docker:list_containers({ filters = { status = 1 } }) end)
        refuse(function() return docker:list_containers({ filters = { status = "running" } }) end)
        refuse(function() return docker:stop_container("web", { signal = "TERM; rm" }) end)
        refuse(function() return docker:logs("web", { tail = -1 }) end)
        refuse(function() return docker:logs("web/..", {}) end)
        refuse(function() return docker:pull_image("nginx?tag=x") end)
        refuse(function() return docker:remove_image("../containers/web") end)
        refuse(function() return docker:exec("web", {}) end)
        refuse(function() return docker:exec("web", { "ls", 1 }) end)
        refuse(function() return docker:create_container("nginx") end)
        refuse(function() return docker:create_container({ Image = "nginx" }, { name = "a/b" }) end)
        refuse(function() return docker:create_container({ Image = { "not", "a", "string" } }) end)
        refuse(function() return docker:create_container({ Image = "nginx", name = "web" }) end)
        refuse(function() return docker:create_container({ Image = "nginx", HostConfig = { Memroy = 1 } }) end)
        refuse(function() return docker:create_network({ Name = true }) end)
        refuse(function() return bollard.connect({ host = "tcp://127.0.0.1:1", tls = { ca = "ca.pem" } }) end)
        refuse(function() return bollard.connect({ host = "tcp://127.0.0.1:1", timeout = -1 }) end)
        refuse(function() return bollard.connect({ host = "tcp://127.0.0.1:1", timeout = 0 }) end)
        refuse(function() return bollard.connect({ hots = "tcp://127.0.0.1:1" }) end)
        refuse(function() return bollard.connect({ host = "gopher://127.0.0.1" }) end)
        refuse(function() return docker:inspect_container("web?size=1") end)
        refuse(function() return docker:stats("../info") end)
        refuse(function() return docker:create_volume({ Name = true }) end)
        refuse(function() return docker:create_volume({ Name = "data", Lables = {} }) end)
        refuse(function() return docker:list_volumes({ filters = { name = "data" } }) end)
        refuse(function() return docker:list_networks({ filter = { name = { "bridge" } } }) end)
        refuse(function() return docker:build_image("", { tag = "app:1" }) end)
        refuse(function() return docker:build_image("", { t = "app 1" }) end)
        refuse(function() return docker:build_image(42, {}) end)
        refuse(function() return docker:build_image("", { rm = "yes" }) end)
        refuse(function() return docker:attach_container("../containers/web", {}) end)
        refuse(function() return docker:attach_container("web", { stdn = true }) end)
        refuse(function() return docker:upload_to_container("web", {}, "") end)
        refuse(function() return docker:upload_to_container("web", { path = "/srv", owner = "me" }, "") end)
        refuse(function() return docker:upload_to_container("web", { path = "/srv" }, {}) end)
        refuse(function() return docker:upload_to_container("web?x", { path = "/srv" }, "") end)
        return refused
        "#,
    );
    assert_eq!(refused.len(), 41);
    let place =
        "bollard.Client:start_container: argument #1 'name': the container must be a name or an id";
    assert!(refused[0].contains(place), "{}", refused[0]);
    assert!(
        refused[3].contains("argument #1 'opts': unknown field `al`"),
        "{}",
        refused[3]
    );
    assert!(
        refused[12].contains("invalid_input: the command must be a list of strings"),
        "{}",
        refused[12]
    );
    assert!(
        refused[17].contains("argument #1 'body': unknown field `name`"),
        "{}",
        refused[17]
    );
    assert!(
        refused[18].contains("HostConfig: unknown field `Memroy`"),
        "{}",
        refused[18]
    );
    assert!(
        refused[21].contains("bollard.connect: invalid_input: option \"timeout\""),
        "{}",
        refused[21]
    );
    let place = "bollard.Client:inspect_container: argument #1 'name': the container must be a name or an id";
    assert!(refused[25].contains(place), "{}", refused[25]);
    assert!(
        refused[28].contains("argument #1 'body': unknown field `Lables`"),
        "{}",
        refused[28]
    );
    assert!(
        refused[30].contains("argument #1 'opts': unknown field `filter`"),
        "{}",
        refused[30]
    );
    assert!(
        refused[31].contains("argument #2 'opts': unknown field `tag`"),
        "{}",
        refused[31]
    );
    assert!(
        refused[32].contains("the image must be a reference"),
        "{}",
        refused[32]
    );
    assert!(
        refused[33].contains("argument #1 'context': expected a string or a buffer"),
        "{}",
        refused[33]
    );
    assert!(
        refused[35].contains("the container must be a name or an id"),
        "{}",
        refused[35]
    );
    assert!(
        refused[36].contains("unknown field `stdn`"),
        "{}",
        refused[36]
    );
    assert!(
        refused[37].contains("argument #2 'opts'"),
        "{}",
        refused[37]
    );
    assert!(
        refused[38].contains("unknown field `owner`"),
        "{}",
        refused[38]
    );
    assert!(
        refused[39].contains("argument #3 'archive': expected a string or a buffer"),
        "{}",
        refused[39]
    );
    assert!(
        daemon.requests().is_empty(),
        "a refused call reached the daemon: {:?}",
        daemon.requests()
    );
}

#[test]
fn a_buffer_is_not_a_field_of_a_body() {
    let fake = daemon::start();
    let (daemon, host) = (fake.daemon.clone(), fake.host.clone());
    let message: String = run(
        &host,
        r#"
        local docker = assert(bollard.connect({ host = ... }))
        local ok, err = pcall(docker.create_container, docker, { Image = buffer.create(2) })
        assert(not ok)
        return tostring(err)
        "#,
    );
    assert!(
        message.contains("argument #1 'body': Image: expected a string, got buffer"),
        "{message}"
    );
    assert!(daemon.requests().is_empty());
}

// ---------------------------------------------------------------------------
// streams
// ---------------------------------------------------------------------------

#[test]
fn logs_are_pieces_by_stream_and_then_the_end() {
    let fake = daemon::start();
    let (daemon, host) = (fake.daemon.clone(), fake.host.clone());
    let (out, iterated, ended, missing): (String, String, bool, String) = run(
        &host,
        r#"
        local docker = assert(bollard.connect({ host = ... }))
        local logs = docker:logs("web", { tail = 2, timestamps = true })
        local out = {}
        while true do
            local piece, err = logs:next()
            assert(err == nil, tostring(err))
            if piece == nil then break end
            table.insert(out, piece.stream .. "=" .. piece.data)
        end
        local again, again_err = logs:next()
        local iterated = {}
        for piece in docker:logs("web"):items() do
            table.insert(iterated, piece.stream)
        end
        -- the request is the stream's: a container that does not exist is the first next()'s error
        local ghost = docker:logs("ghost")
        local none, missing = ghost:next()
        assert(none == nil and missing.kind == "not_found" and missing.reason == "No such container: ghost")
        -- and the error was the end
        local after, after_err = ghost:next()
        assert(after == nil and after_err == nil)
        return table.concat(out), table.concat(iterated, ","), again == nil and again_err == nil, tostring(missing)
        "#,
    );
    assert_eq!(out, "stdout=listening on :80\nstderr=warn: no config\n");
    assert_eq!(iterated, "stdout,stderr");
    assert!(ended, "after the end, next() stays (nil, nil)");
    assert_eq!(
        missing,
        "bollard.Client:logs: not_found: No such container: ghost"
    );
    let seen: Vec<String> = daemon
        .requests()
        .into_iter()
        .filter(|seen| seen.target.contains("/containers/web/logs"))
        .map(|seen| seen.target)
        .collect();
    for part in [
        "tail=2",
        "timestamps=true",
        "stdout=true",
        "stderr=true",
        "follow=false",
    ] {
        assert!(seen[0].contains(part), "{part} is not in {}", seen[0]);
    }
    assert!(seen[1].contains("tail=all"), "{}", seen[1]);
}

#[test]
fn events_arrive_as_they_happen_until_the_stream_is_closed() {
    let fake = daemon::start();
    let (daemon, host) = (fake.daemon.clone(), fake.host.clone());
    let (feed, held) = mpsc::channel(4);
    *daemon.held_open.lock() = Some(held);
    feed.blocking_send(Bytes::from(
        "{\"Type\":\"container\",\"Action\":\"start\",\"Actor\":{\"ID\":\"aaa111\",\"Attributes\":{\"name\":\"web\"}}}\n",
    ))
    .expect("feed");
    let (kind, action, name, ended): (String, String, String, bool) = run(
        &host,
        r#"
        local docker = assert(bollard.connect({ host = ... }))
        local events = docker:events({ filters = { type = { "container" } } })
        local event = assert(events:next())
        events:close()
        local after, err = events:next()
        return event.Type, event.Action, event.Actor.Attributes.name, after == nil and err == nil
        "#,
    );
    assert_eq!(
        (kind.as_str(), action.as_str(), name.as_str()),
        ("container", "start", "web")
    );
    assert!(ended, "a closed stream is at its end");
    // closing dropped the connection: the daemon's side of the body has nobody to send to
    eventually("the daemon to see the stream close", || feed.is_closed());
    let filters = daemon.request_to("/events").target;
    assert!(filters.contains("filters="), "{filters}");
}

#[test]
fn a_stream_stops_with_the_script_that_made_it() {
    let fake = daemon::start();
    let (daemon, host) = (fake.daemon.clone(), fake.host.clone());
    let (feed, held) = mpsc::channel(4);
    *daemon.held_open.lock() = Some(held);
    feed.blocking_send(Bytes::from(frame(1, "first\n")))
        .expect("feed");

    let lua = lua();
    let first: String = run_in(
        &lua,
        &host,
        r#"
        local docker = assert(bollard.connect({ host = ... }))
        following = docker:logs("web", { follow = true })
        return assert(following:next()).data
        "#,
    );
    assert_eq!(first, "first\n");

    // the script still holds the stream (a global), and its Lua state is dropped: the reading task goes with it
    drop(lua);
    eventually("the daemon to see the stream close", || feed.is_closed());
}

/// A stream nobody reads is read all the same, up to its queue: the request is made when the stream is, so `events`
/// misses nothing between the call and the first `next()`.
#[test]
fn a_stream_makes_its_request_when_it_is_made() {
    let fake = daemon::start();
    let (daemon, host) = (fake.daemon.clone(), fake.host.clone());
    let (_feed, held) = mpsc::channel::<Bytes>(4);
    *daemon.held_open.lock() = Some(held);
    let lua = lua();
    let (): () = run_in(
        &lua,
        &host,
        r#"
        local docker = assert(bollard.connect({ host = ... }))
        unread = docker:events()
        "#,
    );
    eventually("the events request, made without a next()", || {
        daemon
            .requests()
            .iter()
            .any(|seen| seen.target.contains("/events"))
    });
}

#[test]
fn a_pull_names_latest_reports_progress_and_fails_as_docker_says() {
    let fake = daemon::start();
    let (daemon, host) = (fake.daemon.clone(), fake.host.clone());
    let (lines, total, failure, kind): (i64, i64, String, String) = run(
        &host,
        r#"
        local docker = assert(bollard.connect({ host = ... }))
        local pull = docker:pull_image("nginx")
        local lines, total = 0, 0
        while true do
            local progress, err = pull:next()
            assert(err == nil, tostring(err))
            if progress == nil then break end
            lines += 1
            if progress.progressDetail and progress.progressDetail.total then
                total = progress.progressDetail.total
            end
        end
        local failing = docker:pull_image("nope:1")
        local failure
        while failure == nil do
            local progress, err = failing:next()
            assert(progress ~= nil or err ~= nil, "the failed pull ended without an error")
            failure = err
        end
        assert(failure.status == nil, "an error inside a stream has no status")
        -- iterating raises what next() returns
        local ok, raised = pcall(function()
            for _ in docker:pull_image("nope:1"):items() do end
        end)
        assert(not ok and tostring(raised):find("api: pull access denied for nope", 1, true), tostring(raised))
        return lines, total, tostring(failure), failure.kind
        "#,
    );
    assert_eq!((lines, total), (3, 10));
    assert_eq!(kind, "api");
    assert_eq!(
        failure,
        "bollard.Client:pull_image: api: pull access denied for nope"
    );
    let pulls: Vec<String> = daemon
        .requests()
        .into_iter()
        .filter(|seen| seen.target.contains("/images/create"))
        .map(|seen| seen.target)
        .collect();
    assert!(
        pulls[0].contains("fromImage=nginx") && pulls[0].contains("tag=latest"),
        "{pulls:?}"
    );
    assert!(
        pulls[1].contains("fromImage=nope") && pulls[1].contains("tag=1"),
        "{pulls:?}"
    );
}

#[test]
fn a_build_sends_its_context_and_options_and_reports_its_progress() {
    let fake = daemon::start();
    let (daemon, host) = (fake.daemon.clone(), fake.host.clone());
    let (lines, total, image, failure): (String, i64, String, String) = run(
        &host,
        r#"
        local docker = assert(bollard.connect({ host = ... }))
        local build = docker:build_image("FROM alpine\0", {
            t = "app:1",
            dockerfile = "build/Dockerfile",
            labels = { app = "agent" },
            buildargs = { VERSION = "2" },
            nocache = true,
            pull = true,
        })
        local lines, total, image = {}, 0, nil
        for progress in build:items() do
            if progress.stream then table.insert(lines, progress.stream) end
            if progress.progressDetail then total = progress.progressDetail.total end
            if progress.aux then image = progress.aux.ID end
        end
        -- a buffer is a context too, and the defaults are Docker's
        assert(docker:build_image(buffer.fromstring("tar"), {}):next())
        local failing = docker:build_image("", { t = "broken" })
        local failure
        while failure == nil do
            local progress, err = failing:next()
            assert(progress ~= nil or err ~= nil, "the failed build ended without an error")
            failure = err
        end
        assert(failure.kind == "api" and failure.status == nil)
        return table.concat(lines), total, image, tostring(failure)
        "#,
    );
    assert_eq!(lines, "Step 1/2 : FROM alpine\nSuccessfully tagged app:1\n");
    assert_eq!((total, image.as_str()), (10, "sha256:built"));
    assert_eq!(
        failure,
        "bollard.Client:build_image: api: The command '/bin/sh -c nope' returned a non-zero code: 127"
    );

    let builds: Vec<Seen> = daemon
        .requests()
        .into_iter()
        .filter(|seen| seen.target.contains("/build"))
        .collect();
    assert_eq!(builds.len(), 3, "{builds:?}");
    assert_eq!(
        (builds[0].method.as_str(), builds[0].body.as_str()),
        ("POST", "FROM alpine\0")
    );
    let query: Vec<(String, String)> = url::form_urlencoded::parse(
        builds[0]
            .target
            .split_once('?')
            .expect("query")
            .1
            .as_bytes(),
    )
    .map(|(key, value)| (key.into_owned(), value.into_owned()))
    .collect();
    let of = |key: &str| {
        query
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, value)| value.clone())
    };
    assert_eq!(of("t").as_deref(), Some("app:1"));
    assert_eq!(of("dockerfile").as_deref(), Some("build/Dockerfile"));
    assert_eq!(of("nocache").as_deref(), Some("true"));
    assert_eq!(of("pull").as_deref(), Some("true"));
    assert_eq!(of("rm").as_deref(), Some("true"));
    assert_eq!(of("forcerm").as_deref(), Some("false"));
    // the classic builder
    assert_eq!(of("version").as_deref(), Some("1"));
    let json = |key: &str| serde_json::from_str::<Json>(&of(key).expect(key)).expect("JSON");
    assert_eq!(json("labels"), json!({ "app": "agent" }));
    assert_eq!(json("buildargs"), json!({ "VERSION": "2" }));
    assert_eq!(builds[1].body, "tar");
    assert!(
        builds[1].target.contains("dockerfile=Dockerfile"),
        "{}",
        builds[1].target
    );
    assert!(!builds[1].target.contains("pull="), "{}", builds[1].target);
}

#[test]
fn an_upload_puts_its_archive_at_the_path() {
    let fake = daemon::start();
    let (daemon, host) = (fake.daemon.clone(), fake.host.clone());
    let missing: String = run(
        &host,
        r#"
        local docker = assert(bollard.connect({ host = ... }))
        assert(docker:upload_to_container("web", { path = "/srv", no_overwrite_dir_non_dir = true }, "a.txt\0"))
        assert(docker:upload_to_container("web", { path = "/srv" }, buffer.fromstring("b")))
        local none, err = docker:upload_to_container("web", { path = "/nowhere" }, "")
        assert(none == nil and err.kind == "not_found")
        return tostring(err)
        "#,
    );
    assert_eq!(
        missing,
        "bollard.Client:upload_to_container: not_found: Could not find the file /nowhere in container web"
    );
    let uploads: Vec<Seen> = daemon
        .requests()
        .into_iter()
        .filter(|seen| seen.target.contains("/containers/web/archive"))
        .collect();
    assert_eq!(uploads.len(), 3, "{uploads:?}");
    assert_eq!(
        (uploads[0].method.as_str(), uploads[0].body.as_str()),
        ("PUT", "a.txt\0")
    );
    assert!(
        uploads[0].target.contains("path=%2Fsrv"),
        "{}",
        uploads[0].target
    );
    assert!(
        uploads[0].target.contains("noOverwriteDirNonDir=true"),
        "{}",
        uploads[0].target
    );
    assert_eq!(uploads[1].body, "b");
    assert!(
        !uploads[1].target.contains("noOverwriteDirNonDir"),
        "{}",
        uploads[1].target
    );
}

// ---------------------------------------------------------------------------
// attach
// ---------------------------------------------------------------------------

#[test]
fn an_attach_reads_the_output_and_writes_the_input_until_it_is_closed() {
    let fake = daemon::start();
    let (daemon, host) = (fake.daemon.clone(), fake.host.clone());
    let (first, rest, closed, missing): (String, String, String, String) = run(
        &host,
        r#"
        local docker = assert(bollard.connect({ host = ... }))
        local attach = assert(docker:attach_container("web", {
            stream = true, stdin = true, stdout = true, stderr = true, detach_keys = "ctrl-x",
        }))
        local first = assert(attach:next())
        assert(attach:write("hello\n") == true)
        assert(attach:write(buffer.fromstring("world")))
        assert(attach:close_input())
        -- closing again does nothing, and the input is closed
        assert(attach:close_input())
        local none, closed = attach:write("late")
        assert(none == nil)
        local rest = {}
        for piece in attach:items() do
            table.insert(rest, piece.stream .. "=" .. piece.data)
        end
        local after, after_err = attach:next()
        assert(after == nil and after_err == nil)
        local ghost, missing = docker:attach_container("ghost", { stream = true, stdout = true })
        assert(ghost == nil)
        return first.stream .. "=" .. first.data, table.concat(rest, "|"), tostring(closed), tostring(missing)
        "#,
    );
    assert_eq!(first, "stdout=ready\n");
    assert_eq!(rest, "stdout=got hello\nworld|stderr=bye\n");
    assert_eq!(
        closed,
        "bollard.Attach:write: closed: the container's input is closed"
    );
    assert_eq!(
        missing,
        "bollard.Client:attach_container: not_found: No such container: ghost"
    );
    assert_eq!(*daemon.inputs.lock(), vec![b"hello\nworld".to_vec()]);
    let attach = daemon.request_to("/containers/web/attach");
    assert_eq!(attach.method, "POST");
    for part in [
        "stream=true",
        "stdin=true",
        "stdout=true",
        "stderr=true",
        "logs=false",
        "detachKeys=ctrl-x",
    ] {
        assert!(
            attach.target.contains(part),
            "{part} is not in {}",
            attach.target
        );
    }
}

#[test]
fn an_attach_closes_with_the_script_that_made_it() {
    let fake = daemon::start();
    let (daemon, host) = (fake.daemon.clone(), fake.host.clone());
    let lua = lua();
    let first: String = run_in(
        &lua,
        &host,
        r#"
        local docker = assert(bollard.connect({ host = ... }))
        attached = assert(docker:attach_container("web", { stream = true, stdin = true, stdout = true }))
        assert(attached:write("unfinished"))
        return assert(attached:next()).data
        "#,
    );
    assert_eq!(first, "ready\n");
    assert!(
        daemon.inputs.lock().is_empty(),
        "the input was closed before the script let go"
    );

    // the script lets go of the attach: the connection goes with it
    let (): () = run_in(&lua, &host, "attached = nil; collectgarbage()");
    eventually("the daemon to see the connection close", || {
        !daemon.inputs.lock().is_empty()
    });
    assert_eq!(*daemon.inputs.lock(), vec![b"unfinished".to_vec()]);
}

/// The same when it is the whole Lua state that stops.
#[test]
fn an_attach_closes_with_the_lua_state() {
    let fake = daemon::start();
    let (daemon, host) = (fake.daemon.clone(), fake.host.clone());
    let lua = lua();
    let (): () = run_in(
        &lua,
        &host,
        r#"
        local docker = assert(bollard.connect({ host = ... }))
        attached = assert(docker:attach_container("web", { stream = true, stdin = true, stdout = true }))
        assert(attached:write("cut off"))
        assert(attached:next())
        "#,
    );
    drop(lua);
    eventually("the daemon to see the connection close", || {
        !daemon.inputs.lock().is_empty()
    });
    assert_eq!(*daemon.inputs.lock(), vec![b"cut off".to_vec()]);
}

// ---------------------------------------------------------------------------
// hostile input
// ---------------------------------------------------------------------------

/// Every function and method with values no caller should pass, one, two and three at a time: nothing panics and
/// nothing hangs. Each call ends in a value, a `(nil, err)` or a raised error; all three are fine.
#[test]
fn no_call_panics_on_hostile_input() {
    let fake = daemon::start();
    let host = fake.host.clone();
    let started = Instant::now();
    let calls: i64 = run(
        &host,
        r#"
            local docker = assert(bollard.connect({ host = ..., timeout = 2 }))
            local self_ref = {}
            self_ref.me = self_ref
            local deep = {}
            do
                local at = deep
                for _ = 1, 300 do
                    at.next = {}
                    at = at.next
                end
            end
            local hostile = {
                true, 0, -1, 1.5, 2 ^ 63, 0 / 0, math.huge, "", "\0", "a\0b", "../..", "%2e%2e", "a b",
                string.rep("x", 100000), "\255\254", {}, { 1, 2 }, { [1] = "a", x = 1 }, self_ref, deep,
                { filters = { a = { b = { 1 } } } }, { signal = "\n" }, { tail = 0 / 0 }, { name = {} },
                { HostConfig = self_ref }, { Labels = deep }, { Image = 0 / 0 },
                function() end, coroutine.create(function() end), buffer.create(1),
                setmetatable({}, { __index = function() error("boom") end }),
            }
            local calls = 0
            local function try(f, ...)
                pcall(f, ...)
                calls += 1
            end
            for _, a in hostile do
                try(bollard.connect, a)
            end
            local methods = {
                "ping", "version", "info", "list_containers", "inspect_container", "create_container",
                "start_container", "stop_container", "restart_container", "kill_container", "pause_container",
                "unpause_container", "rename_container", "remove_container", "logs", "stats", "exec", "list_images", "pull_image",
                "remove_image", "prune_images", "list_volumes", "create_volume", "remove_volume", "prune_volumes",
                "list_networks",
                "create_network", "remove_network", "events", "build_image", "attach_container",
                "upload_to_container",
            }
            for _, name in methods do
                local method = docker[name]
                assert(method, name)
                try(method)
                try(method, docker)
                for _, a in hostile do
                    try(method, a)
                    local made = select(2, pcall(method, docker, a))
                    calls += 1
                    try(method, docker, "web", a)
                    try(method, docker, "web", { "ls" }, a)
                    try(method, docker, { Image = "nginx" }, a)
                    -- a stream a hostile call did make is closed, not left reading
                    if type(made) == "userdata" then pcall(function() made:close() end) end
                end
            end
            return calls
            "#,
    );
    assert!(
        started.elapsed() < Duration::from_secs(120),
        "a hostile call hung"
    );
    assert!(calls > 2000, "only {calls} calls were made");
}
