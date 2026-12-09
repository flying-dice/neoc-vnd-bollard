//! The error of `bollard`: a stable `kind`, and what was said.
//!
//! Every failed call returns `(nil, err)` where `err` is a [`DockerError`]. A script branches on `err.kind`; the
//! `reason` is Docker's own sentence where Docker answered, for a person and not for parsing.

use docker::errors::Error;
use neoc_module::mlua_ir::LuaError;
use serde::Serialize;

/// Why a Docker call failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, thiserror::Error, LuaError)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[shape(module = "bollard")]
pub enum DockerError {
    /// What was asked cannot be sent, or Docker refused it as malformed (HTTP 400): an option out of range, a host
    /// that is not a URL, a certificate that cannot be read.
    #[error("{reason}")]
    InvalidInput {
        /// What was refused, and why.
        reason: String,
    },
    /// No Docker daemon could be reached: there is no socket, nothing listens on it, or the host refused.
    #[error("{reason}")]
    Connect {
        /// What was tried, and how it failed.
        reason: String,
    },
    /// The daemon did not answer within the client's `timeout`.
    #[error("the Docker daemon did not answer in time")]
    TimedOut,
    /// Docker has no such container, image, volume or network (HTTP 404).
    #[error("{reason}")]
    NotFound {
        /// Docker's own sentence.
        reason: String,
    },
    /// The object's state does not allow the request (HTTP 409): a name in use, a running container that was to
    /// be removed, a volume still in use.
    #[error("{reason}")]
    Conflict {
        /// Docker's own sentence.
        reason: String,
    },
    /// Docker answered with any other error: an error status, or an error inside a stream (a pull that failed).
    #[error("{}", api_text(reason, *status))]
    Api {
        /// Docker's own sentence.
        reason: String,
        /// The HTTP status Docker answered with; none for an error Docker reported inside a stream.
        status: Option<u16>,
    },
    /// Docker answered with something this client could not read.
    #[error("{reason}")]
    BadResponse {
        /// What could not be read.
        reason: String,
    },
    /// An attached container's input cannot be written: `close_input()` was called, the connection broke, or the
    /// script stopped.
    #[error("{reason}")]
    Closed {
        /// Why.
        reason: String,
    },
    /// A result was longer than this module reads into memory.
    #[error("the command wrote more than {limit} bytes")]
    TooLarge {
        /// The most bytes that are read.
        limit: u64,
    },
    /// Anything else, reported and never hidden.
    #[error("{reason}")]
    Other {
        /// What went wrong.
        reason: String,
    },
}

/// What stands in for Docker's message when it sent none.
fn no_message(status: u16) -> String {
    format!("Docker answered with status {status}")
}

fn api_text(reason: &str, status: Option<u16>) -> String {
    match status {
        // the sentence that stands in for a message Docker did not send names the status already
        Some(status) if reason != no_message(status) => format!("{reason} (status {status})"),
        _ => reason.to_owned(),
    }
}

impl DockerError {
    pub(super) fn invalid_input(reason: impl Into<String>) -> Self {
        Self::InvalidInput {
            reason: reason.into(),
        }
    }
}

impl From<Error> for DockerError {
    fn from(error: Error) -> Self {
        match error {
            Error::DockerResponseServerError {
                status_code,
                message,
            } => {
                let reason = if message.is_empty() {
                    no_message(status_code)
                } else {
                    message
                };
                match status_code {
                    400 => Self::InvalidInput { reason },
                    404 => Self::NotFound { reason },
                    409 => Self::Conflict { reason },
                    _ => Self::Api {
                        reason,
                        status: Some(status_code),
                    },
                }
            }
            // an error Docker reports inside a 200 response, as a line of a stream (a pull that failed)
            Error::DockerStreamError { error } => Self::Api {
                reason: error,
                status: None,
            },
            Error::SocketNotFoundError(path) => Self::Connect {
                reason: format!(
                    "there is no Docker socket at {path}: is Docker installed and running?"
                ),
            },
            Error::HyperLegacyError { err } => Self::Connect {
                reason: format!("the Docker daemon could not be reached: {}", chain(&err)),
            },
            Error::RequestTimeoutError => Self::TimedOut,
            error @ (Error::JsonDataError { .. }
            | Error::JsonSerdeError { .. }
            | Error::APIVersionParseError {}
            | Error::HyperResponseError { .. }) => Self::BadResponse {
                reason: chain(&error),
            },
            error @ (Error::URLParseError { .. }
            | Error::InvalidURIError { .. }
            | Error::InvalidURIPartsError { .. }
            | Error::UnsupportedURISchemeError { .. }
            | Error::CertPathError { .. }
            | Error::CertMultipleKeys { .. }
            | Error::CertParseError { .. }) => Self::InvalidInput {
                reason: chain(&error),
            },
            other => Self::Other {
                reason: chain(&other),
            },
        }
    }
}

/// `error` and its causes as one line.
fn chain(error: &(dyn std::error::Error + 'static)) -> String {
    let mut out = error.to_string();
    let mut cause = error.source();
    while let Some(inner) = cause {
        let text = inner.to_string();
        if !out.contains(&text) {
            out.push_str(": ");
            out.push_str(&text);
        }
        cause = inner.source();
    }
    out
}

#[cfg(all(test, not(feature = "module")))]
#[path = "error_tests.rs"]
mod tests;
