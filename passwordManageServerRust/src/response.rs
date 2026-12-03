use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Serialize)]
pub struct ApiBody {
    pub code: u16,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    pub success: bool,
}

impl ApiBody {
    pub fn success(message: impl Into<String>, data: Option<Value>) -> Self {
        Self {
            code: 200,
            message: message.into(),
            data,
            success: true,
        }
    }

    pub fn failure(code: u16, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
            success: false,
        }
    }
}

pub fn ok(message: impl Into<String>, data: Option<Value>) -> Response {
    (StatusCode::OK, Json(ApiBody::success(message, data))).into_response()
}

pub fn ok_no_data(message: impl Into<String>) -> Response {
    ok(message, None)
}

pub fn business_error(message: impl Into<String>) -> Response {
    (StatusCode::OK, Json(ApiBody::failure(200, message))).into_response()
}

pub fn fail(status: StatusCode, message: impl Into<String>) -> Response {
    (
        status,
        Json(ApiBody::failure(status.as_u16(), message)),
    )
        .into_response()
}

pub fn fail_code(code: u16, message: impl Into<String>) -> Response {
    let status = StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    fail(status, message)
}

pub fn plain(status: StatusCode, text: impl Into<String>) -> Response {
    (
        status,
        [(axum::http::header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        format!("{}\n", text.into()),
    )
        .into_response()
}
