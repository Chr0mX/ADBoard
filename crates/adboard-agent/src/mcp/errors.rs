//! What a tool or resource can answer when it does not work. The code is stable and machine readable; the message is
//! for the person, and never carries a token, a panic message or an internal path.

use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::ErrorData;
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    InvalidArgs,
    ValidationFailed,
    Forbidden,
    NotFound,
    DeviceOffline,
    StaleFrame,
    DeviceBusy,
    Conflict,
    Unavailable,
    RateLimited,
    Timeout,
    Cancelled,
    Internal,
}

impl Code {
    pub fn as_str(self) -> &'static str {
        match self {
            Code::InvalidArgs => "invalidArgs",
            Code::ValidationFailed => "validationFailed",
            Code::Forbidden => "forbidden",
            Code::NotFound => "notFound",
            Code::DeviceOffline => "deviceOffline",
            Code::StaleFrame => "staleFrame",
            Code::DeviceBusy => "deviceBusy",
            Code::Conflict => "conflict",
            Code::Unavailable => "unavailable",
            Code::RateLimited => "rateLimited",
            Code::Timeout => "timeout",
            Code::Cancelled => "cancelled",
            Code::Internal => "internal",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ToolError {
    pub code: Code,
    pub message: String,
    /// More than a sentence, such as what is wrong with each step of a flow.
    more: Option<(&'static str, Value)>,
}

pub type ToolResult = Result<CallToolResult, ToolError>;

impl ToolError {
    pub fn new(code: Code, message: impl Into<String>) -> Self {
        Self {
            code,
            message: redact(message.into()),
            more: None,
        }
    }

    /// With `name` beside the code and the message.
    pub fn with(mut self, name: &'static str, value: Value) -> Self {
        self.more = Some((name, value));
        self
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(Code::InvalidArgs, message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(Code::NotFound, message)
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(Code::Forbidden, message)
    }

    pub fn internal() -> Self {
        Self::new(
            Code::Internal,
            "ADBoard could not do this. Its log has the details.",
        )
    }

    /// A tool that failed: an ordinary result marked as an error, so the model sees why and can act on it.
    pub fn into_result(self) -> CallToolResult {
        let mut result = CallToolResult::error(vec![ContentBlock::text(format!(
            "{}: {}",
            self.code.as_str(),
            self.message
        ))]);
        let mut error = json!({ "code": self.code.as_str(), "message": self.message });
        if let Some((name, value)) = self.more {
            error[name] = value;
        }
        result.structured_content = Some(json!({ "error": error }));
        result
    }

    /// The same for a resource read, which has no tool result to carry it.
    pub fn into_protocol(self) -> ErrorData {
        let data = Some(json!({ "code": self.code.as_str() }));
        match self.code {
            Code::NotFound => ErrorData::resource_not_found(self.message, data),
            Code::Internal => ErrorData::internal_error(self.message, data),
            _ => ErrorData::invalid_request(self.message, data),
        }
    }
}

/// Messages can quote what an outside program said. Anything that looks like a token or a secret assignment is cut.
pub fn redact(message: String) -> String {
    const MARKS: [&str; 6] = [
        "token=",
        "token:",
        "password=",
        "secret=",
        "authorization:",
        "bearer ",
    ];
    let lower = message.to_ascii_lowercase();
    match MARKS
        .iter()
        .filter_map(|mark| lower.find(mark).map(|at| at + mark.len()))
        .min()
    {
        Some(cut) => format!("{}[removed]", &message[..cut]),
        None => message,
    }
}

/// The message of a result the text of which is returned to a caller, capped so an `adb` dump cannot flood a model.
pub fn short(message: &str) -> String {
    const MAX: usize = 400;
    if message.chars().count() <= MAX {
        return message.to_string();
    }
    let mut out: String = message.chars().take(MAX).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_cut_from_messages() {
        assert_eq!(
            redact("connect failed: token=abc123 refused".into()),
            "connect failed: token=[removed]"
        );
        assert_eq!(
            redact("Authorization: Bearer xyz".into()),
            "Authorization:[removed]"
        );
        assert_eq!(
            redact("the phone is offline".into()),
            "the phone is offline"
        );
    }
}
