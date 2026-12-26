//! Typed HTTP error mapping that never exposes internal filesystem paths or stack traces.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Serialize;

/// Public API error envelope.
#[derive(Debug, Serialize)]
pub struct ErrorBody {
    pub error: String,
    pub code: &'static str,
}

/// Typed application errors mapped safely to HTTP responses.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("{0}")]
    BadRequest(String),

    #[error("Job not found or has expired")]
    NotFound,

    #[error("Rate limit exceeded. Please wait a moment and try again.")]
    RateLimited,

    #[error("{0}")]
    ServiceUnavailable(String),

    #[error("{0}")]
    Conflict(String),

    #[error("An unexpected server error occurred")]
    Internal(String),
}

impl AppError {
    fn status_and_code(&self) -> (StatusCode, &'static str, String) {
        match self {
            Self::BadRequest(msg) => (StatusCode::BAD_REQUEST, "bad_request", msg.clone()),
            Self::NotFound => (
                StatusCode::NOT_FOUND,
                "not_found",
                "Job not found or has expired".to_owned(),
            ),
            Self::RateLimited => (
                StatusCode::TOO_MANY_REQUESTS,
                "rate_limited",
                "Rate limit exceeded. Please wait a minute before starting another job.".to_owned(),
            ),
            Self::ServiceUnavailable(msg) => {
                (StatusCode::SERVICE_UNAVAILABLE, "service_unavailable", msg.clone())
            }
            Self::Conflict(msg) => (StatusCode::CONFLICT, "conflict", msg.clone()),
            Self::Internal(internal_msg) => {
                tracing::error!(detail = %internal_msg, "internal server error");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal_error",
                    "An unexpected server error occurred.".to_owned(),
                )
            }
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, code, error) = self.status_and_code();
        (status, Json(ErrorBody { error, code })).into_response()
    }
}
