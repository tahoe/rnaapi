// Copyright (C) 2025 Dennis Durling
// This file is part of RNAAPI Rust API Client Library, licensed
// under the GNU General Public License v3.0
use thiserror::Error;

/// Error returned by `NaClient`.
#[derive(Clone, Debug, Error)]
#[non_exhaustive]
pub enum NaApiError {
    /// The caller's IP is not allowed.
    #[error("{0}")]
    IpNotAllowed(String),
    /// `API_KEY` is missing, empty, or rejected.
    #[error("{0}")]
    APIKeyInvalid(String),
    /// An unrecognized error.
    #[error("{0}")]
    UnknownError(String),
    /// Client configuration is invalid.
    #[error("{0}")]
    Config(String),
    /// The HTTP request failed.
    #[error("{0}")]
    Request(String),
    /// The API returned an error.
    #[error("{0}")]
    Api(String),
    /// The response could not be decoded.
    #[error("{0}")]
    Deserialize(String),
}
