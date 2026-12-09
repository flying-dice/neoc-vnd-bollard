//! The connection under an `Attach`: bollard's `AttachContainerResults`, a stream of the container's output and a
//! writer to its input over the one connection Docker hijacked.
//!
//! The output is read by a task of the module's runtime into a bounded queue, as a stream's is (see `stream`); the
//! input stays here and is written by the script's calls, which **block until the bytes are sent**. Both end with the
//! script: when it lets go of the `Attach` (or the Lua state closes) the task is aborted and the input dropped, which
//! closes the connection.

use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};

use futures::Stream as FutureStream;
use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::runtime::Runtime;

use super::api::LogPiece;
use super::error::DockerError;
use super::stream::{self, Inner};

/// The container's input, as bollard gives it.
type Input = Pin<Box<dyn AsyncWrite + Send>>;

/// An attached container, as the script's handle holds it.
pub(super) struct Attached {
    pub(super) output: Arc<Inner<LogPiece>>,
    /// `None` once it was closed.
    input: Mutex<Option<Input>>,
    runtime: &'static Runtime,
}

fn closed(reason: &str) -> DockerError {
    DockerError::Closed {
        reason: reason.to_owned(),
    }
}

impl Attached {
    pub(super) fn new(
        runtime: &'static Runtime,
        output: impl FutureStream<Item = Result<LogPiece, DockerError>> + Send + 'static,
        input: Input,
    ) -> Self {
        let output = Inner::new(stream::start(runtime, move |queue| {
            stream::pump(output, queue)
        }));
        Self {
            output,
            input: Mutex::new(Some(input)),
            runtime,
        }
    }

    pub(super) fn write(&self, data: &[u8]) -> Result<(), DockerError> {
        let mut input = self.input.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(writer) = input.as_mut() else {
            return Err(closed("the container's input is closed"));
        };
        let written = self.runtime.block_on(async {
            writer.write_all(data).await?;
            writer.flush().await
        });
        if let Err(e) = written {
            *input = None;
            return Err(DockerError::Closed {
                reason: format!("the container's input could not be written: {e}"),
            });
        }
        Ok(())
    }

    pub(super) fn close_input(&self) -> Result<(), DockerError> {
        let Some(mut writer) = self
            .input
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        else {
            return Ok(());
        };
        self.runtime
            .block_on(writer.shutdown())
            .map_err(|e| DockerError::Closed {
                reason: format!("the container's input could not be closed: {e}"),
            })
    }
}

impl Drop for Attached {
    /// The input is a socket of the module's runtime: it is let go inside that runtime's context, not on the script's
    /// thread, where the garbage collector runs.
    fn drop(&mut self) {
        let _context = self.runtime.enter();
        drop(
            self.input
                .get_mut()
                .unwrap_or_else(PoisonError::into_inner)
                .take(),
        );
    }
}
