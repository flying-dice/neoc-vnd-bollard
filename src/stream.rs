//! What Docker sends over time (a container's logs, the daemon's events, the progress of a pull or a build, an attached
//! container's output), read by a script one item at a time.
//!
//! A stream is a task on the module's runtime that reads Docker's response, and a bounded queue between it and the
//! script. `next()` **blocks the script until the next item arrives** (a native module cannot yield); the queue is
//! bounded, so a script that reads slowly slows the reading down instead of filling memory: Docker's own buffers take
//! up the rest. The task stops when the script closes the stream or lets go of it (the garbage collector drops it), and
//! with the Lua state.
//!
//! The request is sent by the task, not by the call that made the stream: `logs` of a container that does not exist
//! returns a stream, and its first `next()` returns the error. The task starts when the stream is made, so `events`
//! misses nothing between the call and the first `next()`.

use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};

use futures::{Stream as FutureStream, StreamExt};
use neoc_module::mlua::{self, Lua, MultiValue, UserData, UserDataMethods, Value};
use neoc_module::mlua_ir::ir::{Returns, Ty};
use neoc_module::mlua_ir::{IntoLuaRet, IntoReturn, Raise, Registry, Shape, error_value};
use tokio::runtime::Runtime;
use tokio::sync::mpsc;
use tokio::task::AbortHandle;

use super::error::DockerError;

/// How many items wait between Docker and the script before the reading task waits too.
const QUEUE: usize = 64;

/// The reading task's end of a queue.
pub(crate) type Feed<T> = mpsc::Sender<Result<T, DockerError>>;

/// The script's end of a stream: the queue, and the task that fills it, which ends with this.
pub(crate) struct Reader<T> {
    queue: mpsc::Receiver<Result<T, DockerError>>,
    task: AbortHandle,
    runtime: &'static Runtime,
}

impl<T> Reader<T> {
    /// The next item, waiting for it; `None` once the task ended: the source ended, an error was the last item, or the
    /// task was stopped.
    fn next(&mut self) -> Option<Result<T, DockerError>> {
        // what the task already queued is taken without waiting: the task reads ahead of the script
        match self.queue.try_recv() {
            Ok(item) => Some(item),
            Err(mpsc::error::TryRecvError::Empty) => self.runtime.block_on(self.queue.recv()),
            Err(mpsc::error::TryRecvError::Disconnected) => None,
        }
    }
}

impl<T> Drop for Reader<T> {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Start the task that fills a queue (`read`, given the queue's end) on `runtime`.
pub(crate) fn start<T, F, Fut>(runtime: &'static Runtime, read: F) -> Reader<T>
where
    T: Send + 'static,
    F: FnOnce(Feed<T>) -> Fut,
    Fut: Future<Output = ()> + Send + 'static,
{
    let (feed, queue) = mpsc::channel(QUEUE);
    Reader {
        queue,
        task: runtime.spawn(read(feed)).abort_handle(),
        runtime,
    }
}

/// Read `source` to its end, or until nobody takes what it yields.
pub(crate) async fn feed<T, S>(source: impl Future<Output = Result<S, DockerError>>, feed: Feed<T>)
where
    S: FutureStream<Item = Result<T, DockerError>>,
{
    match source.await {
        Ok(stream) => pump(stream, feed).await,
        Err(error) => {
            let _ = feed.send(Err(error)).await;
        }
    }
}

/// Send what `stream` yields into the queue, to its end, its first error, or until nobody takes it.
pub(crate) async fn pump<T, S>(stream: S, feed: Feed<T>)
where
    S: FutureStream<Item = Result<T, DockerError>>,
{
    let mut stream = std::pin::pin!(stream);
    while let Some(item) = stream.next().await {
        // an error ends the stream: Docker sends nothing useful after one
        let failed = item.is_err();
        if feed.send(item).await.is_err() || failed {
            return;
        }
    }
}

/// What a script's handles share: the reader, until the stream ended or was closed.
pub(crate) struct Inner<T> {
    reader: Mutex<Option<Reader<T>>>,
}

impl<T> Inner<T> {
    pub(crate) fn new(reader: Reader<T>) -> Arc<Self> {
        Arc::new(Self {
            reader: Mutex::new(Some(reader)),
        })
    }

    /// The next item, waiting for it: `Ok(None)` at the end (and for ever after), the error of a failed stream once
    /// (it is the end too).
    pub(crate) fn next(&self) -> Result<Option<T>, DockerError> {
        let mut guard = self.reader.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(reader) = guard.as_mut() else {
            return Ok(None);
        };
        match reader.next() {
            Some(Ok(item)) => Ok(Some(item)),
            Some(Err(error)) => {
                *guard = None;
                Err(error)
            }
            None => {
                *guard = None;
                Ok(None)
            }
        }
    }

    /// Stop reading: the task ends, and so does Docker's response. Closing again does nothing.
    pub(crate) fn close(&self) {
        *self.reader.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

/// A stream of `T` that may end in an error: `next()`, `items()` and `close()`.
pub struct Stream<T> {
    inner: Arc<Inner<T>>,
    op: &'static str,
}

impl<T> Stream<T> {
    pub(crate) fn new(reader: Reader<T>) -> Self {
        Self {
            inner: Inner::new(reader),
            op: "",
        }
    }
}

impl<T: Shape> Shape for Stream<T> {
    fn shape(reg: &mut Registry) -> Ty {
        Ty::Stream {
            item: Box::new(T::shape(reg)),
            error: Box::new(DockerError::shape(reg)),
        }
    }
}

impl<T: IntoLuaRet + Send + 'static> IntoLuaRet for Stream<T> {
    fn into_lua_ret(mut self, lua: &Lua, op: &'static str) -> mlua::Result<Value> {
        self.op = op;
        lua.create_userdata(self).map(Value::UserData)
    }
}

impl<T: IntoLuaRet + Send + 'static> UserData for Stream<T> {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("next", |lua, this, ()| next(lua, &this.inner, this.op));
        methods.add_method("items", |lua, this, ()| {
            Items(this.inner.clone()).into_lua_ret(lua, this.op)
        });
        methods.add_method("close", |_, this, ()| {
            this.inner.close();
            Ok(())
        });
    }
}

/// `(item, nil)`, `(nil, err)`, or `(nil, nil)` at the end.
pub(crate) fn next<T: IntoLuaRet>(
    lua: &Lua,
    inner: &Inner<T>,
    op: &'static str,
) -> mlua::Result<MultiValue> {
    let (item, error) = match inner.next() {
        Ok(Some(item)) => (item.into_lua_ret(lua, op)?, Value::Nil),
        Ok(None) => (Value::Nil, Value::Nil),
        Err(error) => (Value::Nil, error_value(&error, lua, op)?),
    };
    Ok(MultiValue::from_vec(vec![item, error]))
}

/// What `items()` returns: a function that gives the next item at each call, `nil` at the end, and raises an error, for
/// `for piece in stream:items() do`.
pub struct Items<T>(pub(crate) Arc<Inner<T>>);

impl<T: Shape> Shape for Items<T> {
    fn shape(reg: &mut Registry) -> Ty {
        Ty::Function {
            params: Vec::new(),
            returns: Box::new(Returns::One {
                ty: Ty::optional(T::shape(reg)),
            }),
        }
    }
}

impl<T: IntoLuaRet + 'static> IntoLuaRet for Items<T> {
    fn into_lua_ret(self, lua: &Lua, op: &'static str) -> mlua::Result<Value> {
        let inner = self.0;
        let next = lua.create_function(move |lua, ()| match inner.next() {
            Ok(Some(item)) => item.into_lua_ret(lua, op),
            Ok(None) => Ok(Value::Nil),
            Err(error) => {
                let text = error.to_string();
                match Err::<(), _>(Raise(error)).into_return(lua, op) {
                    Err(raised) => Err(raised),
                    Ok(_) => Err(mlua::Error::runtime(text)),
                }
            }
        })?;
        Ok(Value::Function(next))
    }
}
