//! A fake Docker daemon on a loopback port, in this process: no test or scenario needs a Docker daemon. It answers the
//! endpoints the module calls with canned bodies in Docker's shapes (and its multiplexed streams, and the hijacked
//! connection of an attach) and keeps every request it saw, so a test can hold the module to what it sent. It runs on a
//! runtime of its own, on threads of its own, so that a script that blocks the calling thread (as every call does)
//! never stops the daemon from answering.
//!
//! Shared by the unit tests (`src/lib_tests.rs`) and the spec (`tests/spec.rs`) through `#[path]`.

#![allow(dead_code)]

use std::convert::Infallible;
use std::sync::Arc;

use bytes::Bytes;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full, StreamBody};
use hyper::body::{Frame, Incoming};
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use parking_lot::Mutex;
use serde_json::{Value as Json, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::runtime::Runtime;
use tokio::sync::mpsc;

/// A request the fake daemon received.
#[derive(Clone, Debug)]
pub struct Seen {
    pub method: String,
    /// The path and query as sent: `/containers/json?all=true`.
    pub target: String,
    pub body: String,
}

#[derive(Default)]
pub struct Daemon {
    pub seen: Mutex<Vec<Seen>>,
    /// What feeds the body of `GET /events` and of a `follow` logs request: the test sends pieces, and dropping the
    /// sender ends the body.
    pub held_open: Mutex<Option<mpsc::Receiver<Bytes>>>,
    /// The ends that feed the bodies this daemon opened itself (when no test put a `held_open`): a body is closed when
    /// its end is, and a client that dropped the connection closes the other side, which `is_closed` sees.
    pub streams: Mutex<Vec<mpsc::Sender<Bytes>>>,
    /// What each attached client wrote to the container's input, once it closed it (or the connection closed).
    pub inputs: Mutex<Vec<Vec<u8>>>,
}

type Body = BoxBody<Bytes, Infallible>;

fn full(status: u16, body: impl Into<Bytes>) -> Response<Body> {
    let mut response = Response::new(Full::new(body.into()).boxed());
    *response.status_mut() = StatusCode::from_u16(status).expect("status");
    response
}

fn answer(status: u16, body: &Json) -> Response<Body> {
    full(status, body.to_string())
}

fn refusal(status: u16, message: &str) -> Response<Body> {
    answer(status, &json!({ "message": message }))
}

/// One frame of Docker's multiplexed output: the stream (1 stdout, 2 stderr), three zero bytes, the length.
pub fn frame(stream: u8, data: &str) -> Vec<u8> {
    let mut out = vec![stream, 0, 0, 0];
    out.extend_from_slice(&u32::try_from(data.len()).expect("length").to_be_bytes());
    out.extend_from_slice(data.as_bytes());
    out
}

/// A volume as Docker describes one (bollard requires every one of these fields).
fn volume() -> Json {
    json!({
        "Name": "data",
        "Driver": "local",
        "Mountpoint": "/var/lib/docker/volumes/data/_data",
        "CreatedAt": "2024-05-01T10:00:00Z",
        "Labels": {},
        "Scope": "local",
        "Options": {},
    })
}

/// An attached container (`POST /containers/web/attach`) on the connection Docker hijacked: it writes `ready` to
/// its output, reads its input to the end, keeps it, and answers with what it read on its output and `bye` on its
/// errors, as multiplexed frames.
async fn attached(daemon: Arc<Daemon>, upgrade: hyper::upgrade::OnUpgrade) {
    let Ok(upgraded) = upgrade.await else { return };
    let mut io = TokioIo::new(upgraded);
    let _ = io.write_all(&frame(1, "ready\n")).await;
    let mut input = Vec::new();
    let _ = io.read_to_end(&mut input).await;
    daemon.inputs.lock().push(input.clone());
    let mut answer = frame(1, &format!("got {}", String::from_utf8_lossy(&input)));
    answer.extend(frame(2, "bye\n"));
    let _ = io.write_all(&answer).await;
    let _ = io.shutdown().await;
}

impl Daemon {
    /// A body that stays open: fed by the receiver a test put in `held_open`.
    fn held_open_body(&self, first: Vec<u8>) -> Response<Body> {
        let pieces = match self.held_open.lock().take() {
            Some(pieces) => pieces,
            None => {
                let (feed, pieces) = mpsc::channel(8);
                feed.try_send(Bytes::from(first))
                    .expect("a new queue has room");
                self.streams.lock().push(feed);
                pieces
            }
        };
        let stream = futures::stream::unfold(pieces, |mut pieces| async {
            pieces
                .recv()
                .await
                .map(|piece| (Ok::<_, Infallible>(Frame::data(piece)), pieces))
        });
        Response::new(BodyExt::boxed(StreamBody::new(stream)))
    }

    fn respond(&self, method: &Method, path: &str, query: &str) -> Response<Body> {
        match (method.as_str(), path) {
            ("GET", "/version") => {
                answer(200, &json!({ "Version": "25.0.3", "ApiVersion": "1.44", "Os": "linux" }))
            }
            ("GET", "/_ping") => full(200, "OK"),
            ("GET", "/info") => answer(200, &json!({ "Containers": 2, "ServerVersion": "25.0.3" })),
            ("GET", "/containers/json") => answer(
                200,
                &json!([
                    {
                        "Id": "aaa111",
                        "Names": ["/web"],
                        "Image": "nginx:1.27",
                        "State": "running",
                        "Status": "Up 2 hours",
                        "Labels": { "com.docker.compose.project": "blog" },
                    },
                    { "Id": "bbb222", "Names": ["/db"], "Image": "postgres:16", "State": "exited", "Labels": {} },
                ]),
            ),
            ("GET", "/containers/web/json") => answer(
                200,
                &json!({
                    "Id": "aaa111",
                    "Name": "/web",
                    "State": { "Status": "running", "Running": true, "Health": null },
                    "Config": { "Image": "nginx:1.27", "Labels": { "app": "web" } },
                }),
            ),
            ("GET", "/containers/ghost/json") | ("POST", "/containers/ghost/start") => {
                refusal(404, "No such container: ghost")
            }
            ("POST", "/containers/create") => answer(201, &json!({ "Id": "ccc333", "Warnings": [] })),
            ("POST", "/containers/web/start") => full(304, ""),
            ("POST", "/containers/web/rename") if query.contains("name=taken") => {
                refusal(409, "Conflict. The container name \"/taken\" is already in use")
            }
            (
                "POST",
                "/containers/web/stop"
                | "/containers/web/restart"
                | "/containers/web/kill"
                | "/containers/web/rename",
            ) => full(204, ""),
            ("DELETE", "/containers/web") if query.contains("force=true") => full(204, ""),
            ("DELETE", "/containers/web") => {
                refusal(409, "cannot remove container \"/web\": container is running")
            }
            ("GET", "/containers/web/logs") if query.contains("follow=true") => {
                self.held_open_body(frame(1, "first
"))
            }
            ("GET", "/containers/web/logs") => {
                let mut body = frame(1, "listening on :80\n");
                body.extend(frame(2, "warn: no config\n"));
                full(200, body)
            }
            ("GET", "/containers/ghost/logs") => refusal(404, "No such container: ghost"),
            ("GET", "/containers/web/stats") => {
                answer(200, &json!({ "name": "/web", "memory_stats": { "usage": 1024, "limit": 4096 } }))
            }
            ("GET", "/images/json") => answer(
                200,
                &json!([{
                    "Id": "sha256:111",
                    "ParentId": "",
                    "RepoTags": ["nginx:1.27"],
                    "RepoDigests": [],
                    "Created": 1_700_000_000,
                    "Size": 1000,
                    "SharedSize": -1,
                    "Labels": {},
                    "Containers": 1,
                }]),
            ),
            ("POST", "/images/create") if query.contains("fromImage=nope") => full(
                200,
                "{\"status\":\"Pulling\"}\n{\"errorDetail\":{\"message\":\"pull access denied for nope\"},\"error\":\"pull access denied for nope\"}\n",
            ),
            ("POST", "/images/create") => full(
                200,
                "{\"status\":\"Pulling from library/nginx\",\"id\":\"1.27\"}\n{\"status\":\"Downloading\",\"id\":\"abc\",\"progressDetail\":{\"current\":5,\"total\":10}}\n{\"status\":\"Status: Downloaded newer image for nginx:1.27\"}\n",
            ),
            ("DELETE", "/images/nginx:1.27") => answer(200, &json!([{ "Untagged": "nginx:1.27" }])),
            ("POST", "/images/prune") => answer(
                200,
                &json!({ "ImagesDeleted": [{ "Deleted": "sha256:222" }], "SpaceReclaimed": 2000 }),
            ),
            ("GET", "/volumes") => answer(200, &json!({ "Volumes": [volume()], "Warnings": [] })),
            ("POST", "/volumes/create") => answer(201, &volume()),
            ("DELETE", "/volumes/data") => refusal(409, "volume is in use"),
            ("POST", "/volumes/prune") => {
                answer(200, &json!({ "VolumesDeleted": ["old"], "SpaceReclaimed": 4096 }))
            }
            ("GET", "/networks") => {
                answer(200, &json!([{ "Id": "n1", "Name": "bridge", "Driver": "bridge" }]))
            }
            ("POST", "/networks/create") => answer(201, &json!({ "Id": "n2", "Warning": "" })),
            ("DELETE", "/networks/backend") => full(204, ""),
            ("GET", "/events") => self.held_open_body(
                b"{\"Type\":\"container\",\"Action\":\"start\",\"Actor\":{\"ID\":\"aaa111\",\"Attributes\":{\"name\":\"web\"}}}
"
                    .to_vec(),
            ),
            ("POST", "/build") if query.contains("t=broken") => full(
                200,
                "{\"stream\":\"Step 1/2 : FROM alpine\\n\"}\n{\"errorDetail\":{\"code\":127,\"message\":\"The command '/bin/sh -c nope' returned a non-zero code: 127\"},\"error\":\"The command '/bin/sh -c nope' returned a non-zero code: 127\"}\n",
            ),
            ("POST", "/build") => full(
                200,
                "{\"stream\":\"Step 1/2 : FROM alpine\\n\"}\n{\"status\":\"Downloading\",\"id\":\"abc\",\"progressDetail\":{\"current\":5,\"total\":10}}\n{\"aux\":{\"ID\":\"sha256:built\"}}\n{\"stream\":\"Successfully tagged app:1\\n\"}\n",
            ),
            ("PUT", "/containers/web/archive") if query.contains("path=%2Fnowhere") => {
                refusal(404, "Could not find the file /nowhere in container web")
            }
            ("PUT", "/containers/web/archive") => full(200, ""),
            ("POST", "/containers/ghost/attach") => refusal(404, "No such container: ghost"),
            _ => refusal(500, &format!("the fake daemon has no {method} {path}")),
        }
    }

    /// The requests seen so far, without the version negotiation.
    pub fn requests(&self) -> Vec<Seen> {
        self.seen
            .lock()
            .iter()
            .filter(|seen| !seen.target.ends_with("/version"))
            .cloned()
            .collect()
    }

    /// The one request to `path` (given without the version prefix or the query).
    pub fn request_to(&self, path: &str) -> Seen {
        let matching: Vec<Seen> = self
            .requests()
            .into_iter()
            .filter(|seen| {
                seen.target
                    .split('?')
                    .next()
                    .is_some_and(|p| p.ends_with(path))
            })
            .collect();
        assert_eq!(matching.len(), 1, "requests to {path}: {matching:?}");
        matching[0].clone()
    }
}

/// A fake daemon and the runtime it runs on; dropping it stops it.
pub struct Fake {
    pub daemon: Arc<Daemon>,
    /// Where it listens, as a `host`: `tcp://127.0.0.1:<port>`.
    pub host: String,
    runtime: Runtime,
}

impl Daemon {
    /// How many of the bodies this daemon opened itself are still open.
    pub fn open_streams(&self) -> usize {
        self.streams
            .lock()
            .iter()
            .filter(|feed| !feed.is_closed())
            .count()
    }
}

impl Fake {
    /// A `host` where the daemon accepts connections and never answers.
    pub fn silent(&self) -> String {
        let listener = self
            .runtime
            .block_on(TcpListener::bind("127.0.0.1:0"))
            .expect("bind");
        let host = format!("tcp://{}", listener.local_addr().expect("address"));
        self.runtime.spawn(async move {
            let mut open = Vec::new();
            while let Ok((stream, _)) = listener.accept().await {
                open.push(stream);
            }
        });
        host
    }
}

/// A `host` on a loopback port nothing listens on: bound, read, and closed again.
pub fn closed_host() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    format!("tcp://{}", listener.local_addr().expect("address"))
}

/// Start a fake daemon on a local port.
pub fn start() -> Fake {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("the daemon's runtime");
    let listener = runtime
        .block_on(TcpListener::bind("127.0.0.1:0"))
        .expect("bind");
    let host = format!("tcp://{}", listener.local_addr().expect("address"));
    let daemon = Arc::new(Daemon::default());
    let serving = Arc::clone(&daemon);
    runtime.spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let daemon = Arc::clone(&serving);
            tokio::spawn(async move {
                let service = service_fn(move |mut request: Request<Incoming>| {
                    let daemon = Arc::clone(&daemon);
                    async move {
                        let method = request.method().clone();
                        let target = request.uri().to_string();
                        // an attach to a container that is there is answered by switching protocols: the connection
                        // is the container's streams from then on
                        let attach = (method == Method::POST
                            && target
                                .split('?')
                                .next()
                                .is_some_and(|path| path.ends_with("/containers/web/attach")))
                        .then(|| hyper::upgrade::on(&mut request));
                        let body = request
                            .into_body()
                            .collect()
                            .await
                            .expect("body")
                            .to_bytes();
                        daemon.seen.lock().push(Seen {
                            method: method.to_string(),
                            target: target.clone(),
                            body: String::from_utf8_lossy(&body).into_owned(),
                        });
                        // a client may name the API version first (`/v1.44/containers/json`): the daemon serves
                        // both forms
                        let (path, query) = target.split_once('?').unwrap_or((&target, ""));
                        let path = path
                            .strip_prefix("/v")
                            .filter(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
                            .and_then(|rest| rest.find('/').map(|slash| &rest[slash..]))
                            .unwrap_or(path);
                        if let Some(upgrade) = attach {
                            tokio::spawn(attached(Arc::clone(&daemon), upgrade));
                            let mut switching = full(101, "");
                            let headers = switching.headers_mut();
                            headers.insert("connection", "Upgrade".parse().expect("header"));
                            headers.insert("upgrade", "tcp".parse().expect("header"));
                            headers.insert(
                                "content-type",
                                "application/vnd.docker.raw-stream".parse().expect("header"),
                            );
                            return Ok::<_, Infallible>(switching);
                        }
                        Ok::<_, Infallible>(daemon.respond(&method, path, query))
                    }
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), service)
                    .with_upgrades()
                    .await;
            });
        }
    });
    Fake {
        daemon,
        host,
        runtime,
    }
}
