//! `require("@bollard")`: the Docker Engine API as a native neoc module. It is the `vnd:bollard` client (the
//! `_legacy` crate), over the same [bollard](https://crates.io/crates/bollard) crate, with the same calls, options,
//! Docker-shaped tables, streams and typed errors.
//!
//! ```lua
//! local bollard = require("@bollard")
//!
//! local docker = assert(bollard.connect())
//! for _, c in assert(docker:list_containers({ all = true })) do
//!     print(c.Names and c.Names[1], c.State)
//! end
//!
//! local made = assert(docker:create_container({
//!     Image = "nginx:1.27",
//!     Labels = { app = "web" },
//!     HostConfig = {
//!         PortBindings = { ["80/tcp"] = { { HostPort = "8088" } } },
//!         RestartPolicy = { Name = "unless-stopped" },
//!     },
//! }, { name = "web" }))
//! assert(docker:start_container(made.Id))
//!
//! for piece in docker:logs("web", { follow = true, tail = 100 }):items() do
//!     print(piece.stream, piece.data)
//! end
//! ```
//!
//! **What differs from the linked module.** A native module cannot yield, so every call **blocks the script until
//! Docker answers** (or the client's `timeout` passes, 120 s unless `connect` says otherwise), and `next()` of a
//! stream blocks until the next item arrives, which for `events` or a `follow` of `logs` can be for ever: close the
//! stream (`close()`) from another place, or read with `until`. Other coroutines of the same script do not run
//! meanwhile. Calls run on a runtime of the module's own (two threads, started by the first call); a stream's reading
//! task runs there too, and stops when the stream is closed or the script lets go of it. The call names are the same
//! as the linked module's, with their underscores; the error text names the call without `vnd:` (`bollard.Client:ping`).
//!
//! **Docker's own shapes.** What Docker returns and what it takes as a body (the configuration of
//! `create_container`, `create_volume`, `create_network`) are bollard's own models, with Docker's field names
//! (`Id`, `Names`, `State`, `HostConfig.PortBindings`): tables typed field by field, read from the models
//! (`mlua_ir::Foreign`), so a field Docker does not have is refused and the declarations know every one. A JSON
//! `null` is `nil`. This module's own options are lower-case (`all`, `force`, `filters`), and an option a call
//! does not have is refused.
//!
//! **Errors.** A call returns `(value, nil)` or `(nil, err)`, where `err` is a [`DockerError`](error::DockerError): its
//! `kind` is stable, and what Docker said is its `reason`. `connect` is the kind of a host with no Docker: there is no
//! socket, or nothing answers on it. An argument of the wrong type, a name that is not one, an option a call does not
//! have are raised, as everywhere.
//!
//! **Connecting.** `connect()` makes a client and sends nothing: the first call does. With no `host` it uses
//! `DOCKER_HOST`, and without that the local socket: `/var/run/docker.sock`, then the per-user sockets of Docker
//! Desktop (`~/.docker/run/docker.sock`) and of a rootless daemon (`$XDG_RUNTIME_DIR/docker.sock`). A client's first call
//! asks the daemon for its API version first, so that an older daemon is spoken to in a version it has.
//!
//! **What reaching Docker means.** Whoever can use the Docker socket can run a container that mounts the host's root: it
//! is root on the host. Nothing here narrows that: a native module has the process's full power, so it is granted by
//! its library name (`--allow bollard`) and a script that holds the grant is trusted with the machine. Grant it to the
//! apps that need it, and no others.
//!
//! **Streams.** Logs, events and the progress of a pull or a build are streams (`stream`): `next()` waits for the next
//! item, `(nil, nil)` is the end, `items()` iterates. A stream belongs to the script that made it and stops with it. So
//! does an `Attach` (`attach_container`), which reads the same way and also writes to the container's input.
//!
//! The API's rules:
//! - An error is a typed [`DockerError`](error::DockerError) (`err.kind`, `err.reason`, `err.status`).
//! - Docker's bodies and answers are typed with bollard's models, so a body with a field Docker does not have, or one of
//!   the wrong type, is refused as a wrong argument with its path. An empty table in a body is an empty list or map,
//!   which is what the field is.
//! - `create_container` takes Docker's body and, after it, the call's own `{ name, platform }`.
//! - A name, an image reference, a signal, an option that is refused is raised as a wrong argument with its place.
//! - A filter's values are always a list (`status = { "running" }`).
//! - TLS is `tls = { ca, cert, key }`.
//! - `logs`, `events`, `pull_image` and `build_image` return the stream itself (they cannot fail before the first
//!   `next()`), and a stream has `items()` and `close()`.
//! - `build_image` takes the build context (a tar archive, as a string of its bytes or a buffer), then its options. It
//!   builds with Docker's classic builder, and what it reports is this module's own record of bollard's `BuildInfo`
//!   (`id`, `stream`, `status`, `progressDetail`, `aux.ID`): bollard's model cannot be given to a script as it is. A
//!   build that fails is the stream's error, not an `errorDetail`.
//! - `attach_container` returns an `Attach`: `next()` and `items()` read the output as `logs` pieces, `write(data)`
//!   writes to the input and waits until it is sent, `close_input()` ends the input. Its options are bollard's, and none
//!   is on unless given. Writing to an input that is closed is `closed`.
//! - `upload_to_container` takes the container, `{ path, no_overwrite_dir_non_dir }` and a tar archive (a string of its
//!   bytes or a buffer).
//! - `exec` with an empty command is refused as `invalid_input`, and what it returns is a typed table.
//! - A volume that is returned (`list_volumes`, `create_volume`) is this module's own record of Docker's volume, with
//!   Docker's field names and its date as text: bollard's model cannot be read field by field yet. It leaves out
//!   `Status` and `ClusterVolume`.
//!
//! Every example in the doc comments below runs as a unit test against a closed loopback port: none reaches a Docker
//! daemon, and each shows the call's arguments and the refusal it gets there (`err.kind == "connect"`).

// What mlua-ir's macros imply for the module below: a script's value is read before the call, so a function takes it
// owned (`needless_pass_by_value`); a module is named after what it exposes (`module_inception`).
#![allow(
    clippy::needless_pass_by_value,
    clippy::module_inception,
    clippy::must_use_candidate,
    clippy::return_self_not_must_use
)]

use neoc_module::{mlua, mlua_ir};

mod args;
mod attach;
mod error;
mod runtime;
mod stream;

/// The Docker Engine API for neoc, over the bollard crate.
#[mlua_ir::module("bollard")]
mod api {
    use std::collections::HashMap;
    use std::future::Future;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Duration;

    use super::mlua::{self, Lua, Value};
    use super::mlua_ir;
    use docker::container::{AttachContainerResults, LogOutput};
    use docker::exec::StartExecResults;
    use docker::models::{
        self, BuildInfoAux, ContainerCreateBody, ContainerCreateResponse, ContainerInspectResponse,
        ContainerStatsResponse, ContainerSummary, CreateImageInfo, EventMessage, ExecConfig,
        ImageDeleteResponseItem, ImagePruneResponse, ImageSummary, Network, NetworkCreateRequest,
        NetworkCreateResponse, SystemInfo, SystemVersion, VolumeCreateRequest, VolumePruneResponse,
    };
    use docker::query_parameters as query;
    use docker::{API_DEFAULT_VERSION, Docker, body_full};
    use futures::StreamExt;
    use mlua_ir::ir::{Field, Ty, TypeBody};
    use mlua_ir::{Bytes, Definition, Foreign, IntoLuaRet, Object, Registry, Shape};
    use serde::{Deserialize, Serialize};
    use time::format_description::well_known::Rfc3339;
    use tokio::runtime::Runtime;
    use tokio::sync::OnceCell;

    use crate::args::{
        AttachContainer, Build, ConnectOptions, ContainerName, CreateContainer, Events,
        ExecOptions, Filtered, ImageRef, Kill, ListContainers, ListImages, Logs, NetworkName, Pull,
        RemoveContainer, RemoveImage, RemoveVolume, Stop, Upload, VolumeName, clamped,
    };
    use crate::attach::Attached;
    use crate::error::DockerError;
    use crate::runtime::runtime;
    use crate::stream::{self, Items, Stream};

    /// How long a call waits for the daemon's answer when `connect` is given no `timeout`: bollard's own default.
    const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);

    /// The most output `exec` reads into memory (both streams together): `vnd:hyper`'s default body cap.
    const MAX_EXEC_OUTPUT: usize = 64 * 1024 * 1024;

    // -----------------------------------------------------------------------------------------------------------
    // Connecting
    // -----------------------------------------------------------------------------------------------------------

    /// A client for one daemon. Cheap to clone: every clone is the same client.
    #[derive(Clone, Object)]
    pub struct Client {
        inner: Arc<ClientInner>,
    }

    struct ClientInner {
        docker: Docker,
        /// Set once the client and the daemon agreed on an API version (see [`Client::api`]).
        negotiated: OnceCell<()>,
        /// The module's runtime: the one every call waits on and every stream is read on.
        runtime: &'static Runtime,
    }

    impl Client {
        /// Wait for `call` on the module's runtime.
        fn block<T>(
            &self,
            call: impl Future<Output = Result<T, DockerError>>,
        ) -> Result<T, DockerError> {
            self.inner.runtime.block_on(call)
        }

        /// The bollard client, after its first use asked the daemon which API version it speaks, so that the two
        /// use the newest both have: a daemon refuses a request that names a version newer than its own. (bollard
        /// 0.20 happens to send no version at all, which a daemon answers in its own; the question is asked so
        /// that this module does not depend on that.) A failed attempt (no daemon yet) is made again by the next
        /// call.
        async fn api(&self) -> Result<Docker, DockerError> {
            self.inner
                .negotiated
                .get_or_try_init(|| async {
                    // a clone shares the version the negotiation sets
                    self.inner.docker.clone().negotiate_version().await?;
                    Ok::<(), DockerError>(())
                })
                .await?;
            Ok(self.inner.docker.clone())
        }

        /// A stream of what `source` yields. The method that returns it does not wait: the stream's task makes
        /// the request, after the client settled its API version.
        fn stream<T, S>(
            &self,
            source: impl FnOnce(&Docker) -> S + Send + 'static,
        ) -> stream::Reader<T>
        where
            T: Send + 'static,
            S: futures::Stream<Item = Result<T, DockerError>> + Send + 'static,
        {
            let client = self.clone();
            stream::start(self.inner.runtime, move |queue| {
                stream::feed(
                    async move {
                        let docker = client.api().await?;
                        Ok(source(&docker))
                    },
                    queue,
                )
            })
        }
    }

    /// A client for a Docker daemon. Nothing is sent until the client's first call, so a host nothing answers on
    /// is the `connect` error of that call; a host with no Docker socket at all is the `connect` error of this
    /// one. Reaching Docker is root on its host: a script given this module is trusted with the machine.
    ///
    /// ```luau
    /// -- the usual call is `bollard.connect()`, or `{ host = "tcp://10.0.0.5:2375", timeout = 10 }` for a remote
    /// -- daemon; here, a socket that is not there, and a client for a loopback port nothing listens on
    /// local none, err = bollard.connect({ host = "unix:///nowhere/docker.sock" })
    /// assert(none == nil and err ~= nil and err.kind == "connect")
    /// local docker = assert(bollard.connect({ host = "tcp://127.0.0.1:1", timeout = 10 }))
    /// local pong, refused = docker:ping()
    /// assert(pong == nil and refused ~= nil and refused.kind == "connect")
    /// ```
    pub fn connect(opts: ConnectOptions) -> Result<Client, DockerError> {
        let runtime = runtime().map_err(|reason| DockerError::Other { reason })?;
        let _context = runtime.enter();
        let docker = open(opts)?;
        Ok(Client {
            inner: Arc::new(ClientInner {
                docker,
                negotiated: OnceCell::new(),
                runtime,
            }),
        })
    }

    fn open(opts: ConnectOptions) -> Result<Docker, DockerError> {
        let timeout = match opts.timeout {
            None => DEFAULT_TIMEOUT,
            Some(secs) if secs.is_finite() && secs > 0.0 => Duration::try_from_secs_f64(secs)
                .map_err(|_| DockerError::invalid_input("option \"timeout\" is too long"))?,
            Some(_) => {
                return Err(DockerError::invalid_input(
                    "option \"timeout\" must be more than zero seconds",
                ));
            }
        };
        let host = match opts.host {
            Some(host) => host,
            None => default_host()?,
        };
        // a bare path is the socket at that path
        let host = if host.starts_with('/') {
            format!("unix://{host}")
        } else {
            host
        };
        let docker = match opts.tls {
            None => Docker::connect_with_host(&host)?,
            Some(tls) => Docker::connect_with_ssl(
                &host,
                Path::new(&tls.key),
                Path::new(&tls.cert),
                Path::new(&tls.ca),
                DEFAULT_TIMEOUT.as_secs(),
                API_DEFAULT_VERSION,
            )?,
        };
        Ok(docker.with_timeout(timeout))
    }

    /// `DOCKER_HOST`, or where a local daemon listens.
    fn default_host() -> Result<String, DockerError> {
        if let Some(host) = std::env::var("DOCKER_HOST")
            .ok()
            .filter(|host| !host.is_empty())
        {
            return Ok(host);
        }
        local_host()
    }

    /// Docker's named pipe: a pipe is not a file to look for, so a daemon that is not there is the `connect` error
    /// of the client's first call.
    #[cfg(windows)]
    #[allow(clippy::unnecessary_wraps)] // the other platforms' can fail
    fn local_host() -> Result<String, DockerError> {
        Ok("npipe:////./pipe/docker_engine".to_owned())
    }

    /// The first local socket that exists.
    #[cfg(not(windows))]
    fn local_host() -> Result<String, DockerError> {
        let sockets = local_sockets();
        match sockets.iter().find(|socket| socket.exists()) {
            Some(socket) => Ok(format!("unix://{}", socket.display())),
            None => {
                let tried: Vec<String> = sockets
                    .iter()
                    .map(|socket| socket.display().to_string())
                    .collect();
                Err(DockerError::Connect {
                    reason: format!(
                        "there is no Docker socket ({}): is Docker installed and running? Set DOCKER_HOST, or pass `host`, for a daemon elsewhere",
                        tried.join(", ")
                    ),
                })
            }
        }
    }

    /// Where a local daemon listens, most common first: the system socket, Docker Desktop's per-user socket (macOS
    /// and Linux, when its system-wide link is off) and a rootless daemon's.
    #[cfg_attr(windows, allow(dead_code))]
    fn local_sockets() -> Vec<PathBuf> {
        let mut sockets = vec![PathBuf::from("/var/run/docker.sock")];
        if let Some(home) = std::env::var_os("HOME").filter(|home| !home.is_empty()) {
            sockets.push(Path::new(&home).join(".docker/run/docker.sock"));
        }
        if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR").filter(|dir| !dir.is_empty()) {
            sockets.push(Path::new(&runtime).join("docker.sock"));
        }
        sockets
    }

    // -----------------------------------------------------------------------------------------------------------
    // Calls
    // -----------------------------------------------------------------------------------------------------------

    /// Which of a container's outputs a piece came from.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Shape)]
    #[serde(rename_all = "snake_case")]
    pub enum Output {
        /// Its standard output.
        Stdout,
        /// Its standard error.
        Stderr,
        /// What was written to its standard input.
        Stdin,
        /// Everything a container with a TTY writes: the terminal has one output.
        Console,
    }

    impl Output {
        /// The name a script sees (the same as serde writes it).
        fn name(self) -> &'static str {
            match self {
                Self::Stdout => "stdout",
                Self::Stderr => "stderr",
                Self::Stdin => "stdin",
                Self::Console => "console",
            }
        }
    }

    /// A piece of a container's output.
    #[derive(Debug, Clone)]
    pub struct LogPiece {
        /// Which output it came from.
        pub stream: Output,
        /// What was written, byte for byte.
        pub data: Bytes,
    }

    /// A piece is made into its table by hand, not through serde: a stream of logs makes thousands of them, and the
    /// two fields are all there is.
    impl IntoLuaRet for LogPiece {
        fn into_lua_ret(self, lua: &Lua, _: &'static str) -> mlua::Result<Value> {
            let piece = lua.create_table_with_capacity(0, 2)?;
            piece.raw_set("stream", self.stream.name())?;
            piece.raw_set("data", lua.create_string(&self.data.0)?)?;
            Ok(Value::Table(piece))
        }
    }

    impl Shape for LogPiece {
        fn shape(reg: &mut Registry) -> Ty {
            let stream = Output::shape(reg);
            let field = |name: &str, doc: &str, ty| Field {
                name: name.to_owned(),
                doc: Some(doc.to_owned()),
                ty,
                default: None,
                readonly: false,
            };
            reg.named(
                "LogPiece",
                Some("bollard"),
                std::any::type_name::<Self>(),
                |_| Definition {
                    doc: Some("A piece of a container's output.".to_owned()),
                    body: TypeBody::Record {
                        fields: vec![
                            field("stream", "Which output it came from.", stream),
                            field("data", "What was written, byte for byte.", Ty::String),
                        ],
                    },
                },
            )
        }
    }

    /// Bytes go to the script as the raw bytes they came as (a Lua string, whatever its bytes: a `String` field would
    /// refuse what is not UTF-8); `Bytes` declares them `string`.
    fn raw_bytes<S: serde::Serializer>(bytes: &Bytes, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(bytes)
    }

    fn log_piece(piece: Result<LogOutput, docker::errors::Error>) -> Result<LogPiece, DockerError> {
        let (stream, data) = match piece? {
            LogOutput::StdOut { message } => (Output::Stdout, message),
            LogOutput::StdErr { message } => (Output::Stderr, message),
            LogOutput::StdIn { message } => (Output::Stdin, message),
            LogOutput::Console { message } => (Output::Console, message),
        };
        Ok(LogPiece {
            stream,
            data: Bytes(data.to_vec()),
        })
    }

    /// What a command run by `exec` left.
    #[derive(Debug, Clone, Serialize, Shape)]
    pub struct Exec {
        /// How the command exited; none when Docker does not know (the container stopped under it).
        pub exit_code: Option<i64>,
        /// What it wrote to its standard output, byte for byte.
        #[serde(serialize_with = "raw_bytes")]
        pub stdout: Bytes,
        /// What it wrote to its standard error, byte for byte.
        #[serde(serialize_with = "raw_bytes")]
        pub stderr: Bytes,
    }

    /// Where a volume is known: on its host only, or across a swarm.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Shape)]
    #[serde(rename_all = "snake_case")]
    pub enum VolumeScope {
        /// On the host it was made on.
        Local,
        /// On every node of the swarm.
        Global,
    }

    /// How much a volume holds and how many containers use it. Docker only counts them for its disk usage report.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Shape)]
    #[serde(rename_all = "PascalCase")]
    pub struct VolumeUsage {
        /// The bytes the volume holds; `-1` when Docker did not count them.
        pub size: i64,
        /// The containers that use the volume; `-1` when Docker did not count them.
        pub ref_count: i64,
    }

    /// A volume, with Docker's field names.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Shape)]
    #[serde(rename_all = "PascalCase")]
    pub struct Volume {
        /// The volume's name.
        pub name: String,
        /// The driver that keeps it (`local`).
        pub driver: String,
        /// Where it is on the host.
        pub mountpoint: String,
        /// When it was made, as RFC 3339 text (`2024-05-01T10:00:00Z`).
        pub created_at: Option<String>,
        /// Its labels.
        pub labels: HashMap<String, String>,
        /// Where it is known.
        pub scope: Option<VolumeScope>,
        /// The options its driver was given.
        pub options: HashMap<String, String>,
        /// Its size and use, when Docker counted them.
        pub usage_data: Option<VolumeUsage>,
    }

    impl TryFrom<models::Volume> for Volume {
        type Error = DockerError;

        fn try_from(volume: models::Volume) -> Result<Self, DockerError> {
            let created_at = volume
                .created_at
                .map(|date| date.format(&Rfc3339))
                .transpose()
                .map_err(|e| DockerError::BadResponse {
                    reason: format!("the volume's CreatedAt is no date: {e}"),
                })?;
            Ok(Self {
                name: volume.name,
                driver: volume.driver,
                mountpoint: volume.mountpoint,
                created_at,
                labels: volume.labels,
                scope: match volume.scope {
                    Some(models::VolumeScopeEnum::LOCAL) => Some(VolumeScope::Local),
                    Some(models::VolumeScopeEnum::GLOBAL) => Some(VolumeScope::Global),
                    Some(models::VolumeScopeEnum::EMPTY) | None => None,
                },
                options: volume.options,
                usage_data: volume.usage_data.map(|usage| VolumeUsage {
                    size: usage.size,
                    ref_count: usage.ref_count,
                }),
            })
        }
    }

    /// What `list_volumes` returns: Docker's `{ Volumes, Warnings }`.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Shape)]
    #[serde(rename_all = "PascalCase")]
    pub struct VolumeList {
        /// The volumes.
        pub volumes: Vec<Volume>,
        /// What Docker warns of while listing them.
        pub warnings: Vec<String>,
    }

    /// How far a step of a build has got: Docker's `progressDetail`.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Shape)]
    pub struct ProgressDetail {
        /// What is done (bytes, for a download).
        pub current: Option<i64>,
        /// What there is to do.
        pub total: Option<i64>,
    }

    /// The image a build made: Docker's `aux`.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Shape)]
    pub struct ImageId {
        /// Its id (`sha256:...`).
        #[serde(rename = "ID")]
        pub id: Option<String>,
    }

    /// What a build reports as it goes, with Docker's field names: a line of its output (`stream`), the status of a
    /// pull it makes (`status`, `id`, `progressDetail`), or the image it made (`aux.ID`).
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Shape)]
    pub struct BuildInfo {
        /// What the status is about (a layer).
        pub id: Option<String>,
        /// A piece of the build's output (`Step 1/3 : FROM alpine`), with its line ends.
        pub stream: Option<String>,
        /// A status (`Downloading`).
        pub status: Option<String>,
        /// How far the status has got.
        #[serde(rename = "progressDetail")]
        pub progress_detail: Option<ProgressDetail>,
        /// The image the build made.
        pub aux: Option<ImageId>,
    }

    impl From<models::BuildInfo> for BuildInfo {
        fn from(info: models::BuildInfo) -> Self {
            Self {
                id: info.id,
                stream: info.stream,
                status: info.status,
                progress_detail: info.progress_detail.map(|detail| ProgressDetail {
                    current: detail.current,
                    total: detail.total,
                }),
                // the classic builder reports the image's id; BuildKit's status is not asked for
                aux: match info.aux {
                    Some(BuildInfoAux::Default(image)) => Some(ImageId { id: image.id }),
                    Some(BuildInfoAux::BuildKit(_)) | None => None,
                },
            }
        }
    }

    #[mlua_ir::object]
    impl Client {
        /// Ask the daemon whether it is there: `true`, or the error (`connect` when no daemon answers).
        pub fn ping(&self) -> Result<(), DockerError> {
            self.block(async {
                self.api().await?.ping().await?;
                Ok(())
            })
        }

        /// The daemon's version: Docker's `/version` (`Version`, `ApiVersion`, `Os`, `Arch`, ...).
        pub fn version(&self) -> Result<Foreign<SystemVersion>, DockerError> {
            self.block(async { Ok(Foreign(self.api().await?.version().await?)) })
        }

        /// The daemon's system information: Docker's `/info` (`Containers`, `Images`, `ServerVersion`,
        /// `OperatingSystem`, ...).
        pub fn info(&self) -> Result<Foreign<SystemInfo>, DockerError> {
            self.block(async { Ok(Foreign(self.api().await?.info().await?)) })
        }

        /// The containers, as Docker's summaries (`Id`, `Names`, `Image`, `State`, `Status`, `Labels`, `Ports`,
        /// ...). Only running ones unless `all`.
        ///
        /// ```luau
        /// -- a client for a loopback port nothing listens on, so that no daemon is reached: the call is refused as `connect`
        /// local docker = assert(bollard.connect({ host = "tcp://127.0.0.1:1", timeout = 2 }))
        /// -- with a daemon: for _, container in assert(docker:list_containers(...)) do print(container.Id, container.State) end
        /// local blog, err = docker:list_containers({
        ///     all = true,
        ///     filters = { label = { "com.docker.compose.project=blog" } },
        /// })
        /// assert(blog == nil and err.kind == "connect")
        /// ```
        pub fn list_containers(
            &self,
            opts: ListContainers,
        ) -> Result<Foreign<Vec<ContainerSummary>>, DockerError> {
            self.block(async {
                let options = query::ListContainersOptions {
                    all: opts.all,
                    limit: opts.limit.map(clamped),
                    size: opts.size,
                    filters: opts.filters,
                };
                Ok(Foreign(
                    self.api().await?.list_containers(Some(options)).await?,
                ))
            })
        }

        /// Docker's inspection of a container, by name or id (`Id`, `State`, `Config.Labels`, `HostConfig`,
        /// `NetworkSettings`, ...), or `(nil, nil)` when there is no such container.
        ///
        /// ```luau
        /// -- a client for a loopback port nothing listens on, so that no daemon is reached: the call is refused as `connect`
        /// local docker = assert(bollard.connect({ host = "tcp://127.0.0.1:1", timeout = 2 }))
        /// -- with a daemon: `web` is the table, or (nil, nil) when there is no such container
        /// local web, err = docker:inspect_container("web")
        /// assert(web == nil and err.kind == "connect")
        /// ```
        pub fn inspect_container(
            &self,
            name: ContainerName,
        ) -> Result<Option<Foreign<ContainerInspectResponse>>, DockerError> {
            self.block(async {
                let inspected = self
                    .api()
                    .await?
                    .inspect_container(&name.0, None::<query::InspectContainerOptions>)
                    .await
                    .map_err(DockerError::from);
                match inspected {
                    Ok(container) => Ok(Some(Foreign(container))),
                    Err(DockerError::NotFound { .. }) => Ok(None),
                    Err(e) => Err(e),
                }
            })
        }

        /// Create a container (not started) from Docker's create body, with Docker's field names. Returns
        /// `{ Id, Warnings }`. The image must be on the host already (`pull_image`): a missing one is `not_found`;
        /// a name in use is `conflict`.
        ///
        /// ```luau
        /// -- this call changes the daemon, so the example never reaches one: a socket that is not there is refused by
        /// -- `connect`, before any call
        /// local docker, err = bollard.connect({ host = "unix:///nowhere/docker.sock" })
        /// assert(docker == nil and err.kind == "connect")
        /// -- with a daemon: local made = assert(docker:create_container({
        /// --     Image = "nginx:1.27",
        /// --     Env = { "A=1" },
        /// --     HostConfig = {
        /// --         Binds = { "/srv/www:/usr/share/nginx/html:ro" },
        /// --         PortBindings = { ["80/tcp"] = { { HostPort = "8088" } } },
        /// --         RestartPolicy = { Name = "unless-stopped" },
        /// --     },
        /// -- }, { name = "web" })); assert(docker:start_container(made.Id))
        /// ```
        pub fn create_container(
            &self,
            body: Foreign<ContainerCreateBody>,
            opts: CreateContainer,
        ) -> Result<Foreign<ContainerCreateResponse>, DockerError> {
            self.block(async {
                let options = query::CreateContainerOptions {
                    name: opts.name.map(|name| name.0),
                    platform: opts.platform.unwrap_or_default(),
                };
                Ok(Foreign(
                    self.api()
                        .await?
                        .create_container(Some(options), body.0)
                        .await?,
                ))
            })
        }

        /// Start a container. Starting a running one succeeds.
        pub fn start_container(&self, name: ContainerName) -> Result<(), DockerError> {
            self.block(async {
                self.api()
                    .await?
                    .start_container(&name.0, None::<query::StartContainerOptions>)
                    .await?;
                Ok(())
            })
        }

        /// Stop a container: Docker sends `signal`, waits `timeout` seconds and then kills it. Stopping a stopped
        /// one succeeds.
        pub fn stop_container(&self, name: ContainerName, opts: Stop) -> Result<(), DockerError> {
            self.block(async {
                let options = query::StopContainerOptions {
                    signal: opts.signal.map(|signal| signal.0),
                    t: opts.timeout,
                };
                self.api()
                    .await?
                    .stop_container(&name.0, Some(options))
                    .await?;
                Ok(())
            })
        }

        /// Stop a container as `stop_container` does and start it again.
        pub fn restart_container(
            &self,
            name: ContainerName,
            opts: Stop,
        ) -> Result<(), DockerError> {
            self.block(async {
                let options = query::RestartContainerOptions {
                    signal: opts.signal.map(|signal| signal.0),
                    t: opts.timeout,
                };
                self.api()
                    .await?
                    .restart_container(&name.0, Some(options))
                    .await?;
                Ok(())
            })
        }

        /// Give a container a new name. A name another container has is `conflict`.
        pub fn rename_container(
            &self,
            name: ContainerName,
            new_name: ContainerName,
        ) -> Result<(), DockerError> {
            self.block(async {
                let options = query::RenameContainerOptions { name: new_name.0 };
                self.api().await?.rename_container(&name.0, options).await?;
                Ok(())
            })
        }

        /// Send a signal to a running container (`SIGKILL` unless `signal`; `SIGHUP` to make a server reload). A
        /// container that is not running is `conflict`.
        pub fn kill_container(&self, name: ContainerName, opts: Kill) -> Result<(), DockerError> {
            self.block(async {
                let options = query::KillContainerOptions {
                    signal: opts
                        .signal
                        .map_or_else(|| "SIGKILL".to_owned(), |signal| signal.0),
                };
                self.api()
                    .await?
                    .kill_container(&name.0, Some(options))
                    .await?;
                Ok(())
            })
        }

        /// Suspend every process of a running container.
        pub fn pause_container(&self, name: ContainerName) -> Result<(), DockerError> {
            self.block(async {
                self.api().await?.pause_container(&name.0).await?;
                Ok(())
            })
        }

        /// Resume a paused container.
        pub fn unpause_container(&self, name: ContainerName) -> Result<(), DockerError> {
            self.block(async {
                self.api().await?.unpause_container(&name.0).await?;
                Ok(())
            })
        }

        /// Remove a container. A running one is `conflict` unless `force`, which kills it first.
        pub fn remove_container(
            &self,
            name: ContainerName,
            opts: RemoveContainer,
        ) -> Result<(), DockerError> {
            self.block(async {
                let options = query::RemoveContainerOptions {
                    force: opts.force,
                    v: opts.volumes,
                    link: false,
                };
                self.api()
                    .await?
                    .remove_container(&name.0, Some(options))
                    .await?;
                Ok(())
            })
        }

        /// A container's output, as a stream of pieces (a container with a TTY sends everything as `"console"`).
        /// The stream ends after what there is, or with `follow` stays open for new output until the container
        /// stops. A container that does not exist is the error of the first `next()`.
        ///
        /// ```luau
        /// -- a client for a loopback port nothing listens on, so that no daemon is reached: the call is refused as `connect`
        /// local docker = assert(bollard.connect({ host = "tcp://127.0.0.1:1", timeout = 2 }))
        /// local logs = docker:logs("web", { tail = 100 })
        /// -- with a daemon: loop on logs:next() until it returns (nil, nil), printing piece.stream and piece.data
        /// local piece, err = logs:next()
        /// assert(piece == nil and err.kind == "connect")
        /// local after, after_err = logs:next()
        /// assert(after == nil and after_err == nil) -- the error was the end
        /// ```
        pub fn logs(&self, name: ContainerName, opts: Logs) -> Stream<LogPiece> {
            let options = query::LogsOptions {
                follow: opts.follow,
                stdout: opts.stdout,
                stderr: opts.stderr,
                since: opts.since.map_or(0, clamped),
                until: opts.until.map_or(0, clamped),
                timestamps: opts.timestamps,
                tail: opts
                    .tail
                    .map_or_else(|| "all".to_owned(), |lines| lines.to_string()),
            };
            Stream::new(
                self.stream(move |docker| docker.logs(&name.0, Some(options)).map(log_piece)),
            )
        }

        /// One reading of a container's resource use: Docker's stats (`cpu_stats`, `memory_stats`, `networks`,
        /// `blkio_stats`, ...).
        pub fn stats(
            &self,
            name: ContainerName,
        ) -> Result<Foreign<ContainerStatsResponse>, DockerError> {
            self.block(async {
                let options = query::StatsOptions {
                    stream: false,
                    one_shot: true,
                };
                let reading = self.api().await?.stats(&name.0, Some(options)).next().await;
                match reading {
                    Some(reading) => Ok(Foreign(reading?)),
                    None => Err(DockerError::BadResponse {
                        reason: "Docker sent no stats".to_owned(),
                    }),
                }
            })
        }

        /// Run a command in a running container and wait for it: the program, then its arguments. Returns its exit
        /// code and what it wrote (at most 64 MiB together, `too_large` past that); a command that fails is a
        /// result with a non-zero `exit_code`, not an error.
        ///
        /// ```luau
        /// -- this call runs a command in a container, so the example never reaches a daemon: a socket that is not
        /// -- there is refused by `connect`, before any call
        /// local docker, err = bollard.connect({ host = "unix:///nowhere/docker.sock" })
        /// assert(docker == nil and err.kind == "connect")
        /// -- with a daemon: local ran = assert(docker:exec("web", { "nginx", "-t" })); assert(ran.exit_code == 0, ran.stderr)
        /// ```
        pub fn exec(
            &self,
            name: ContainerName,
            cmd: Vec<String>,
            opts: ExecOptions,
        ) -> Result<Exec, DockerError> {
            self.block(async {
                if cmd.is_empty() {
                    return Err(DockerError::invalid_input(
                        "the command must be a list of strings: the program, then its arguments",
                    ));
                }
                let config = ExecConfig {
                    attach_stdout: Some(true),
                    attach_stderr: Some(true),
                    cmd: Some(cmd),
                    env: opts.env,
                    user: opts.user,
                    working_dir: opts.working_dir,
                    privileged: opts.privileged,
                    ..Default::default()
                };
                exec(self.api().await?, name.0, config).await
            })
        }

        /// Attach to a container's streams, as `docker attach` does: Docker hijacks the connection, which then
        /// carries the container's output one way and its input the other. Returns an `Attach`: its `next()` and
        /// `items()` read the output as `logs` gives it (a container with a TTY sends everything as `"console"`),
        /// `write` writes to the input, `close_input` ends it. A container that does not exist is `not_found`.
        ///
        /// ```luau
        /// -- this call opens a container's input, so the example never reaches a daemon: a socket that is not
        /// -- there is refused by `connect`, before any call
        /// local docker, err = bollard.connect({ host = "unix:///nowhere/docker.sock" })
        /// assert(docker == nil and err.kind == "connect")
        /// -- with a daemon: local attach = assert(docker:attach_container("agent", { stream = true, stdin = true, stdout = true }))
        /// -- attach:write(...) sends to the container's input, attach:next() reads its output, and
        /// -- attach:close_input() ends the input
        /// ```
        pub fn attach_container(
            &self,
            name: ContainerName,
            opts: AttachContainer,
        ) -> Result<Attach, DockerError> {
            let AttachContainerResults { output, input } = self.block(async {
                let options = query::AttachContainerOptions {
                    detach_keys: opts.detach_keys,
                    logs: opts.logs,
                    stream: opts.stream,
                    stdin: opts.stdin,
                    stdout: opts.stdout,
                    stderr: opts.stderr,
                };
                Ok(self
                    .api()
                    .await?
                    .attach_container(&name.0, Some(options))
                    .await?)
            })?;
            let attached = Attached::new(self.inner.runtime, output.map(log_piece), input);
            Ok(Attach {
                attached: Arc::new(attached),
            })
        }

        /// Unpack a tar archive (a string of its bytes, or a buffer) into a directory of a container, which need not
        /// be running. A directory that is not there is `not_found`.
        ///
        /// ```luau
        /// -- this call writes into a container, so the example never reaches a daemon: a socket that is not
        /// -- there is refused by `connect`, before any call
        /// local docker, err = bollard.connect({ host = "unix:///nowhere/docker.sock" })
        /// assert(docker == nil and err.kind == "connect")
        /// -- with a daemon: local archive = "..." -- a tar archive
        /// -- assert(docker:upload_to_container("web", { path = "/usr/share/nginx/html" }, archive))
        /// ```
        pub fn upload_to_container(
            &self,
            name: ContainerName,
            opts: Upload,
            archive: Bytes,
        ) -> Result<(), DockerError> {
            self.block(async {
                let options = query::UploadToContainerOptions {
                    path: opts.path,
                    no_overwrite_dir_non_dir: opts
                        .no_overwrite_dir_non_dir
                        .unwrap_or(false)
                        .then(|| "true".to_owned()),
                    ..Default::default()
                };
                self.api()
                    .await?
                    .upload_to_container(&name.0, Some(options), body_full(archive.0.into()))
                    .await?;
                Ok(())
            })
        }

        /// The images on the host, as Docker's summaries (`Id`, `RepoTags`, `Size`, `Created`, `Containers`, ...).
        pub fn list_images(
            &self,
            opts: ListImages,
        ) -> Result<Foreign<Vec<ImageSummary>>, DockerError> {
            self.block(async {
                let options = query::ListImagesOptions {
                    all: opts.all,
                    digests: opts.digests,
                    filters: opts.filters,
                    ..Default::default()
                };
                Ok(Foreign(self.api().await?.list_images(Some(options)).await?))
            })
        }

        /// Pull an image from its registry: a stream of Docker's progress (`status`, `id`,
        /// `progressDetail = { current, total }`), which ends when the pull is over. `nginx` pulls `nginx:latest`,
        /// never every tag. The pull runs as the stream is read and stops if the stream is closed; a pull that
        /// fails (no such image, no network) is the error of a `next()`.
        ///
        /// ```luau
        /// -- this call pulls an image onto the daemon, so the example never reaches one: a socket that is not
        /// -- there is refused by `connect`, before any call
        /// local docker, err = bollard.connect({ host = "unix:///nowhere/docker.sock" })
        /// assert(docker == nil and err.kind == "connect")
        /// -- with a daemon: for progress in docker:pull_image("nginx:1.27"):items() do print(progress.status) end
        /// ```
        pub fn pull_image(&self, image: ImageRef, opts: Pull) -> Stream<Foreign<CreateImageInfo>> {
            let (repository, tag) = image.pull_target();
            let options = query::CreateImageOptions {
                from_image: Some(repository),
                tag,
                platform: opts.platform.unwrap_or_default(),
                ..Default::default()
            };
            // a pull that fails does so inside a 200 response, as a progress line: bollard makes it an error
            Stream::new(self.stream(move |docker| {
                docker
                    .create_image(Some(options), None, None)
                    .map(|progress| Ok(Foreign(progress?)))
            }))
        }

        /// Build an image from a build context: a tar archive (a string of its bytes, or a buffer) that holds the
        /// Dockerfile and what it copies. A stream of Docker's progress (`stream`, `status`, `aux.ID`), which ends
        /// when the build is over. It uses Docker's classic builder. The build runs as the stream is read and stops if
        /// the stream is closed; a build that fails (a step that fails, a Dockerfile that is not there) is the error
        /// of a `next()`.
        ///
        /// ```luau
        /// -- this call builds an image on the daemon, so the example never reaches one: a socket that is not
        /// -- there is refused by `connect`, before any call
        /// local docker, err = bollard.connect({ host = "unix:///nowhere/docker.sock" })
        /// assert(docker == nil and err.kind == "connect")
        /// -- with a daemon: local context = "..." -- a tar archive with a Dockerfile in it
        /// -- local build = docker:build_image(context, { t = "app:1", buildargs = { VERSION = "1" } })
        /// -- for progress in build:items() do if progress.stream then print(progress.stream) end end
        /// ```
        pub fn build_image(&self, context: Bytes, opts: Build) -> Stream<BuildInfo> {
            let options = query::BuildImageOptions {
                t: opts.t.map(|t| t.0),
                dockerfile: opts.dockerfile,
                labels: opts.labels,
                buildargs: opts.buildargs,
                rm: opts.rm,
                forcerm: opts.forcerm,
                nocache: opts.nocache,
                pull: opts.pull.then(|| "true".to_owned()),
                version: query::BuilderVersion::BuilderV1,
                ..Default::default()
            };
            let client = self.clone();
            // the progress borrows the client it was asked of, so the task holds both
            Stream::new(stream::start(self.inner.runtime, move |queue| async move {
                match client.api().await {
                    Ok(docker) => {
                        let progress =
                            docker.build_image(options, None, Some(body_full(context.0.into())));
                        // a build that fails does so inside a 200 response, as a progress line: bollard makes it an
                        // error
                        stream::pump(progress.map(|info| Ok(BuildInfo::from(info?))), queue).await;
                    }
                    Err(error) => {
                        let _ = queue.send(Err(error)).await;
                    }
                }
            }))
        }

        /// Remove an image, by reference or id: Docker's list of what was untagged and deleted. An image a
        /// container uses is `conflict` unless `force`.
        pub fn remove_image(
            &self,
            image: ImageRef,
            opts: RemoveImage,
        ) -> Result<Foreign<Vec<ImageDeleteResponseItem>>, DockerError> {
            self.block(async {
                let options = query::RemoveImageOptions {
                    force: opts.force,
                    noprune: opts.noprune,
                    ..Default::default()
                };
                Ok(Foreign(
                    self.api()
                        .await?
                        .remove_image(&image.0, Some(options), None)
                        .await?,
                ))
            })
        }

        /// Remove the images no container uses: only the dangling ones (untagged, `<none>`) unless
        /// `filters = { dangling = { "false" } }`, which takes every unused one. Returns Docker's
        /// `{ ImagesDeleted, SpaceReclaimed }`.
        ///
        /// ```luau
        /// -- this call deletes images, so the example never reaches a daemon: a socket that is not there is refused
        /// -- by `connect`, before any call
        /// local docker, err = bollard.connect({ host = "unix:///nowhere/docker.sock" })
        /// assert(docker == nil and err.kind == "connect")
        /// -- with a daemon: local pruned = assert(docker:prune_images()); print(pruned.SpaceReclaimed)
        /// ```
        pub fn prune_images(
            &self,
            opts: Filtered,
        ) -> Result<Foreign<ImagePruneResponse>, DockerError> {
            self.block(async {
                let options = query::PruneImagesOptions {
                    filters: opts.filters,
                };
                Ok(Foreign(
                    self.api().await?.prune_images(Some(options)).await?,
                ))
            })
        }

        /// The volumes: `{ Volumes, Warnings }`, each volume with Docker's field names (`Name`, `Driver`,
        /// `Mountpoint`, `Labels`, ...).
        ///
        /// ```luau
        /// -- a client for a loopback port nothing listens on, so that no daemon is reached: the call is refused as `connect`
        /// local docker = assert(bollard.connect({ host = "tcp://127.0.0.1:1", timeout = 2 }))
        /// -- with a daemon: for _, volume in assert(docker:list_volumes(...)).Volumes do print(volume.Name) end
        /// local volumes, err = docker:list_volumes({ filters = { label = { "app=web" } } })
        /// assert(volumes == nil and err.kind == "connect")
        /// ```
        pub fn list_volumes(&self, opts: Filtered) -> Result<VolumeList, DockerError> {
            self.block(async {
                let options = query::ListVolumesOptions {
                    filters: opts.filters,
                };
                let listed = self.api().await?.list_volumes(Some(options)).await?;
                let volumes = listed
                    .volumes
                    .unwrap_or_default()
                    .into_iter()
                    .map(Volume::try_from);
                Ok(VolumeList {
                    volumes: volumes.collect::<Result<_, _>>()?,
                    warnings: listed.warnings.unwrap_or_default(),
                })
            })
        }

        /// Create a volume from Docker's create body (`{ Name = "data", Labels = { ... } }`; without a `Name`
        /// Docker makes one up). Returns the volume. Creating one that exists returns it.
        pub fn create_volume(
            &self,
            body: Foreign<VolumeCreateRequest>,
        ) -> Result<Volume, DockerError> {
            self.block(async { self.api().await?.create_volume(body.0).await?.try_into() })
        }

        /// Remove a volume. One a container uses is `conflict`.
        pub fn remove_volume(
            &self,
            name: VolumeName,
            opts: RemoveVolume,
        ) -> Result<(), DockerError> {
            self.block(async {
                let options = query::RemoveVolumeOptions { force: opts.force };
                self.api()
                    .await?
                    .remove_volume(&name.0, Some(options))
                    .await?;
                Ok(())
            })
        }

        /// Remove the volumes no container uses, and their data with them: since Docker 23 only the anonymous ones
        /// unless `filters = { all = { "true" } }`, which takes the named ones too. Returns Docker's
        /// `{ VolumesDeleted, SpaceReclaimed }`.
        pub fn prune_volumes(
            &self,
            opts: Filtered,
        ) -> Result<Foreign<VolumePruneResponse>, DockerError> {
            self.block(async {
                let options = query::PruneVolumesOptions {
                    filters: opts.filters,
                };
                Ok(Foreign(
                    self.api().await?.prune_volumes(Some(options)).await?,
                ))
            })
        }

        /// The networks, as Docker's list (`Id`, `Name`, `Driver`, `Scope`, `Labels`, ...).
        pub fn list_networks(&self, opts: Filtered) -> Result<Foreign<Vec<Network>>, DockerError> {
            self.block(async {
                let options = query::ListNetworksOptions {
                    filters: opts.filters,
                };
                Ok(Foreign(
                    self.api().await?.list_networks(Some(options)).await?,
                ))
            })
        }

        /// Create a network from Docker's create body (`{ Name = "backend", Driver = "bridge", Labels = { ... } }`).
        /// Returns `{ Id, Warning }`. A name in use is `conflict`.
        pub fn create_network(
            &self,
            body: Foreign<NetworkCreateRequest>,
        ) -> Result<Foreign<NetworkCreateResponse>, DockerError> {
            self.block(async { Ok(Foreign(self.api().await?.create_network(body.0).await?)) })
        }

        /// Remove a network, by name or id. One with containers attached is an error (`api`: Docker answers 403).
        pub fn remove_network(&self, name: NetworkName) -> Result<(), DockerError> {
            self.block(async {
                self.api().await?.remove_network(&name.0).await?;
                Ok(())
            })
        }

        /// What happens on the daemon from now on, as a stream of Docker's events (`Type = "container"`,
        /// `Action = "start"`, `Actor = { ID, Attributes }`, `time`, ...). Without `until` the stream stays open
        /// until it is closed.
        ///
        /// ```luau
        /// -- a client for a loopback port nothing listens on, so that no daemon is reached: the call is refused as `connect`
        /// local docker = assert(bollard.connect({ host = "tcp://127.0.0.1:1", timeout = 2 }))
        /// local events = docker:events({ filters = { type = { "container" }, event = { "start", "die" } } })
        /// -- with a daemon: local event = assert(events:next()); print(event.Action, event.Actor and event.Actor.ID)
        /// local event, err = events:next()
        /// assert(event == nil and err.kind == "connect")
        /// events:close()
        /// ```
        pub fn events(&self, opts: Events) -> Stream<Foreign<EventMessage>> {
            let options = query::EventsOptions {
                since: opts.since.map(|time| time.to_string()),
                until: opts.until.map(|time| time.to_string()),
                filters: opts.filters,
            };
            Stream::new(self.stream(move |docker| {
                docker
                    .events(Some(options))
                    .map(|event| Ok(Foreign(event?)))
            }))
        }
    }

    /// A container's streams, attached (`attach_container`). It belongs to the script that made it and closes with
    /// it, or when the script lets go of it.
    #[derive(Clone, Object)]
    pub struct Attach {
        attached: Arc<Attached>,
    }

    #[mlua_ir::object]
    impl Attach {
        /// The next piece of the container's output: `(piece, nil)`; `(nil, nil)` at the end (the container
        /// stopped, or the connection closed); or `(nil, err)`, after which nothing follows.
        pub fn next(&self) -> Result<Option<LogPiece>, DockerError> {
            self.attached.output.next()
        }

        /// The output as an iterator, which raises what `next()` returns as an error.
        ///
        /// ```luau
        /// -- a client for a loopback port nothing listens on, so that no daemon is reached: the call is refused as `connect`
        /// local docker = assert(bollard.connect({ host = "tcp://127.0.0.1:1", timeout = 2 }))
        /// -- with a daemon: for piece in attach:items() do print(piece.stream, piece.data) end, on what attach_container returned
        /// local attach, err = docker:attach_container("web", { stream = true, stdout = true, stderr = true })
        /// assert(attach == nil and err.kind == "connect")
        /// ```
        pub fn items(&self) -> AttachItems {
            AttachItems(self.attached.clone())
        }

        /// Write to the container's input (a string of bytes, or a buffer), and wait until it is sent. The
        /// container's input must have been attached (`stdin`), and the container made with its input open
        /// (`OpenStdin`). An input that was closed is `closed`.
        pub fn write(&self, data: Bytes) -> Result<(), DockerError> {
            self.attached.write(&data.0)
        }

        /// Close the container's input: the container reads its end. The output can still be read. Closing again
        /// does nothing.
        pub fn close_input(&self) -> Result<(), DockerError> {
            self.attached.close_input()
        }
    }

    /// What `Attach:items()` returns: the output iterator of `stream::Items`, but holding the whole attached
    /// connection, so that the input stays open for as long as the iterator lives, even when the script lets go of
    /// the `Attach` itself (`for piece in docker:attach_container(...):items() do`).
    pub struct AttachItems(Arc<Attached>);

    impl Shape for AttachItems {
        fn shape(reg: &mut mlua_ir::Registry) -> mlua_ir::ir::Ty {
            <Items<LogPiece> as Shape>::shape(reg)
        }
    }

    impl mlua_ir::IntoLuaRet for AttachItems {
        fn into_lua_ret(
            self,
            lua: &neoc_module::mlua::Lua,
            op: &'static str,
        ) -> neoc_module::mlua::Result<neoc_module::mlua::Value> {
            use mlua_ir::{IntoReturn, Raise};
            use neoc_module::mlua::{Error, Value};

            let attached = self.0;
            let next = lua.create_function(move |lua, ()| match attached.output.next() {
                Ok(Some(piece)) => mlua_ir::IntoLuaRet::into_lua_ret(piece, lua, op),
                Ok(None) => Ok(Value::Nil),
                Err(error) => {
                    let text = error.to_string();
                    match Err::<(), _>(Raise(error)).into_return(lua, op) {
                        Err(raised) => Err(raised),
                        Ok(_) => Err(Error::runtime(text)),
                    }
                }
            })?;
            Ok(Value::Function(next))
        }
    }

    /// Run a command in a container, read what it writes to the end, then ask how it exited.
    async fn exec(docker: Docker, name: String, config: ExecConfig) -> Result<Exec, DockerError> {
        let created = docker.create_exec(&name, config).await?;
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        if let StartExecResults::Attached { mut output, .. } =
            docker.start_exec(&created.id, None).await?
        {
            while let Some(piece) = output.next().await {
                let (into, data) = match piece? {
                    LogOutput::StdErr { message } => (&mut stderr, message),
                    LogOutput::StdOut { message } | LogOutput::Console { message } => {
                        (&mut stdout, message)
                    }
                    LogOutput::StdIn { .. } => continue,
                };
                into.extend_from_slice(&data);
                if stdout.len() + stderr.len() > MAX_EXEC_OUTPUT {
                    return Err(DockerError::TooLarge {
                        limit: MAX_EXEC_OUTPUT as u64,
                    });
                }
            }
        }
        let exit_code = docker.inspect_exec(&created.id).await?.exit_code;
        Ok(Exec {
            exit_code,
            stdout: Bytes(stdout),
            stderr: Bytes(stderr),
        })
    }
}

neoc_module::module!(bollard, api);

#[cfg(all(test, not(feature = "module")))]
#[path = "lib_tests.rs"]
mod tests;
