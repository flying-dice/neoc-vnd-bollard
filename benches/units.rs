//! Unit benches: instructions per call of the module's own functions, counted by callgrind (gungraun), with Luau
//! embedded. Deterministic, so a change of 1% shows. The neoc module kit runs them (`kit units`, and
//! `-- --save-baseline=NAME` / `-- --baseline=NAME` to compare).
//!
//! Every call goes to bench/server.py, the loopback fake Docker daemon the kit's bench times against Lute with, started
//! in a process of its own by each bench's setup (which is not counted, and neither is stopping it: the setup hands the
//! server back with the result). Callgrind counts the thread that makes the call, so what is counted is the work of the
//! module on the script's thread: reading the arguments, the request, waiting, and turning the answer into Lua values.
//! The work of the runtime's own threads (hyper's connection) is not in the count. `crate_list_large` is the floor: the
//! same list through the bollard crate alone, from Rust, on a runtime of its own: what `list_large` can approach.

use std::hint::black_box;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

use gungraun::prelude::*;
use neoc_module::mlua::prelude::*;

/// bench/workloads.lua's sizes and bodies, in a Lua state of their own.
fn workloads(lua: &Lua) -> LuaTable {
    lua.load(include_str!("../bench/workloads.lua"))
        .eval()
        .expect("workloads.lua runs")
}

/// The fake daemon, in a process of its own; stopped when dropped.
struct Server {
    child: Child,
    port: u16,
}

impl Server {
    fn start() -> Self {
        let mut child = Command::new("python3")
            .args([
                "-u",
                concat!(env!("CARGO_MANIFEST_DIR"), "/bench/server.py"),
            ])
            .stdout(Stdio::piped())
            .spawn()
            .expect("python3 starts bench/server.py");
        let mut line = String::new();
        BufReader::new(child.stdout.take().expect("piped"))
            .read_line(&mut line)
            .expect("the server says its port");
        Self {
            port: line.trim().parse().expect("a port"),
            child,
        }
    }

    fn host(&self) -> String {
        format!("tcp://127.0.0.1:{}", self.port)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A Lua state as neoc sets one up, the module's table in it, and a client of a fresh server that has answered once (the
/// version it negotiates, and the connection it keeps, are the setup's).
struct Client {
    lua: Lua,
    docker: LuaTable,
    _server: Server,
}

fn client() -> Client {
    let server = Server::start();
    let lua = neoc_module::testing::lua();
    let exports = bollard::bollard(&lua).unwrap();
    let docker: LuaTable = exports
        .get::<LuaFunction>("connect")
        .unwrap()
        .call(lua.create_table_from([("host", server.host())]).unwrap())
        .unwrap();
    let ping: LuaFunction = docker.get("ping").unwrap();
    let _: LuaValue = ping.call(&docker).unwrap();
    Client {
        lua,
        docker,
        _server: server,
    }
}

impl Client {
    fn method(&self, name: &str) -> LuaFunction {
        self.docker.get(name).unwrap()
    }
}

/// A Lua value built by bench/workloads.lua's function `name`.
fn from_workloads(lua: &Lua, name: &str) -> LuaValue {
    workloads(lua)
        .get::<LuaFunction>(name)
        .unwrap()
        .call(())
        .unwrap()
}

// connect: a client for a daemon, which sends nothing.
#[library_benchmark]
#[bench::connect(setup = Server::start)]
fn connect(server: Server) -> (Server, Lua, LuaValue) {
    let lua = neoc_module::testing::lua();
    let exports = bollard::bollard(&lua).unwrap();
    let options = lua.create_table_from([("host", server.host())]).unwrap();
    let client: LuaValue = black_box(exports.get::<LuaFunction>("connect").unwrap())
        .call(black_box(options))
        .unwrap();
    (server, lua, client)
}

// ping: a request with no arguments and an answer of one word.
#[library_benchmark]
#[bench::ping(setup = client)]
fn ping(client: Client) -> (Client, LuaValue) {
    let method = client.method("ping");
    let answer: LuaValue = black_box(&method).call(black_box(&client.docker)).unwrap();
    (client, answer)
}

// list_containers: the arguments are an options table; the answer is Docker's list, read field by field into Lua tables.
#[library_benchmark]
#[bench::small(args = (2), setup = client_and_limit)]
#[bench::large(args = (500), setup = client_and_limit)]
fn list_containers((client, options): (Client, LuaTable)) -> (Client, LuaValue) {
    let method = client.method("list_containers");
    let list: LuaValue = black_box(&method)
        .call((black_box(&client.docker), black_box(options)))
        .unwrap();
    (client, list)
}

fn client_and_limit(limit: i64) -> (Client, LuaTable) {
    let client = client();
    let options = client.lua.create_table_from([("limit", limit)]).unwrap();
    (client, options)
}

// inspect_container: one nested table back.
#[library_benchmark]
#[bench::inspect(setup = client)]
fn inspect_container(client: Client) -> (Client, LuaValue) {
    let method = client.method("inspect_container");
    let web: LuaValue = black_box(&method)
        .call((black_box(&client.docker), "web"))
        .unwrap();
    (client, web)
}

// create_container: Docker's body read from a Lua table (every field checked against the model), sent as JSON.
#[library_benchmark]
#[bench::create(setup = client_and_body)]
fn create_container((client, body): (Client, LuaValue)) -> (Client, LuaValue) {
    let method = client.method("create_container");
    let made: LuaValue = black_box(&method)
        .call((black_box(&client.docker), black_box(body)))
        .unwrap();
    (client, made)
}

fn client_and_body() -> (Client, LuaValue) {
    let client = client();
    let body = from_workloads(&client.lua, "create_body");
    (client, body)
}

// logs: 200 lines of Docker's multiplexed frames, read through a stream: one next() each, the pieces made into tables.
#[library_benchmark]
#[bench::logs(setup = client)]
fn logs(client: Client) -> (Client, i64) {
    let method = client.method("logs");
    let stream: LuaAnyUserData = black_box(&method)
        .call((black_box(&client.docker), "web"))
        .unwrap();
    let mut pieces = 0;
    loop {
        let (piece, _): (LuaValue, LuaValue) = stream.call_method("next", ()).unwrap();
        if piece.is_nil() {
            break;
        }
        pieces += 1;
    }
    (client, pieces)
}

// upload_to_container: a 64 KiB archive read from a Lua string and sent.
#[library_benchmark]
#[bench::upload(setup = client_and_archive)]
fn upload_to_container((client, archive): (Client, LuaValue)) -> (Client, LuaValue) {
    let method = client.method("upload_to_container");
    let path = client.lua.create_table_from([("path", "/srv")]).unwrap();
    let done: LuaValue = black_box(&method)
        .call((black_box(&client.docker), "web", path, black_box(archive)))
        .unwrap();
    (client, done)
}

fn client_and_archive() -> (Client, LuaValue) {
    let client = client();
    let archive = from_workloads(&client.lua, "archive");
    (client, archive)
}

/// The bollard crate alone: a client of a fresh server that has answered once, and the runtime it runs on.
struct Crate {
    docker: docker::Docker,
    runtime: tokio::runtime::Runtime,
    _server: Server,
}

fn crate_client() -> Crate {
    let server = Server::start();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let docker = {
        let _context = runtime.enter();
        docker::Docker::connect_with_host(&server.host()).unwrap()
    };
    runtime.block_on(async {
        let docker = docker.clone();
        docker.negotiate_version().await.unwrap();
    });
    runtime.block_on(docker.ping()).unwrap();
    Crate {
        docker,
        runtime,
        _server: server,
    }
}

// the floor: the same list of 500 containers, through the crate alone, into the crate's own types.
#[library_benchmark]
#[bench::crate_list_large(setup = crate_client)]
fn crate_list_large(crate_client: Crate) -> (Crate, usize) {
    let options = docker::query_parameters::ListContainersOptions {
        limit: Some(500),
        ..Default::default()
    };
    let list = crate_client
        .runtime
        .block_on(black_box(&crate_client.docker).list_containers(Some(black_box(options))))
        .unwrap();
    let count = list.len();
    (crate_client, count)
}

library_benchmark_group!(
    name = units,
    benchmarks = [
        connect,
        ping,
        list_containers,
        inspect_container,
        create_container,
        logs,
        upload_to_container,
        crate_list_large
    ]
);
main!(library_benchmark_groups = units);
