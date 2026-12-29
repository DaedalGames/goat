//! Discord REST v10 passive reader and human-confirmed reply client.

mod protocol;
mod types;

#[cfg(test)]
mod tests;

use std::fmt;
use std::time::Duration;

use reqwest::StatusCode;
use reqwest::header::AUTHORIZATION;
use serde_json::json;

use self::protocol::{
    RawDiscordMessage, RawPostedMessage, build_bot_auth_header, classify_http_error,
    sanitize_error_text,
};

pub use self::types::{
    DISCORD_API_V10_BASE_URL, DISCORD_MAX_FETCH_LIMIT, DISCORD_MAX_MESSAGE_CHARS,
    DISCORD_PASSIVE_TOKEN_SECRET_KEY, DiscordPassiveConfig, DiscordPassiveError,
    DiscordPassiveMessage, DiscordPassiveToken, DiscordPostedMessage, compare_snowflakes,
    validate_snowflake,
};

/// Lightweight, strictly REST-only Discord API v10 client.
///
/// Opens zero Gateway WebSockets and never follows HTTP redirects (preventing credential leakage
/// across origins).
#[derive(Clone)]
pub struct DiscordPassiveClient {
    http: reqwest::Client,
    base_url: String,
    request_timeout: Duration,
}

impl fmt::Debug for DiscordPassiveClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DiscordPassiveClient")
            .field("base_url", &self.base_url)
            .field("request_timeout", &self.request_timeout)
            .finish()
    }
}

impl DiscordPassiveClient {
    /// Builds a client targeting Discord's production REST v10 endpoint.
    pub fn new() -> Result<Self, DiscordPassiveError> {
        Self::with_config(DiscordPassiveConfig::default())
    }

    /// Builds a client with a custom `base_url` (e.g., local mock HTTP server in tests).
    pub fn with_base_url(base_url: impl Into<String>) -> Result<Self, DiscordPassiveError> {
        Self::with_config(DiscordPassiveConfig {
            base_url: base_url.into(),
            ..DiscordPassiveConfig::default()
        })
    }

    /// Builds a client with explicit configuration.
    pub fn with_config(config: DiscordPassiveConfig) -> Result<Self, DiscordPassiveError> {
        let trimmed = config.base_url.trim().trim_end_matches('/').to_owned();
        let parsed =
            url::Url::parse(&trimmed).map_err(|err| DiscordPassiveError::InvalidInput {
                field: "base_url",
                message: format!("must be a valid http(s) URL: {err}"),
            })?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(DiscordPassiveError::InvalidInput {
                field: "base_url",
                message: "must use http or https scheme".to_owned(),
            });
        }
        let http = reqwest::Client::builder()
            .connect_timeout(config.connect_timeout)
            .timeout(config.request_timeout)
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(&config.user_agent)
            .build()
            .map_err(|err| DiscordPassiveError::Ambiguous {
                message: format!("failed to build Discord HTTP client: {err}"),
            })?;
        Ok(Self {
            http,
            base_url: trimmed,
            request_timeout: config.request_timeout,
        })
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    async fn execute_request(
        request: reqwest::RequestBuilder,
        token: &str,
        send_err_label: &str,
        read_err_label: &str,
    ) -> Result<(StatusCode, String), DiscordPassiveError> {
        let response = request
            .send()
            .await
            .map_err(|err| DiscordPassiveError::Ambiguous {
                message: sanitize_error_text(&format!("{send_err_label}: {err}"), token),
            })?;

        let status = response.status();
        let headers = response.headers().clone();
        let body = response
            .text()
            .await
            .map_err(|err| DiscordPassiveError::Ambiguous {
                message: sanitize_error_text(&format!("{read_err_label}: {err}"), token),
            })?;

        if !status.is_success() {
            return Err(classify_http_error(status.as_u16(), &headers, &body, token));
        }

        Ok((status, body))
    }

    /// Fetches messages in `channel_id` strictly after `after_snowflake` (when provided), clamping
    /// `limit` to `1..=50` and returning results sorted in ascending numeric snowflake order.
    pub async fn fetch_messages_after(
        &self,
        token: &str,
        channel_id: &str,
        after_snowflake: Option<&str>,
        limit: u8,
    ) -> Result<Vec<DiscordPassiveMessage>, DiscordPassiveError> {
        let auth_header = build_bot_auth_header(token)?;
        let channel_id = validate_snowflake("channel_id", channel_id)?;
        let after = after_snowflake
            .map(|id| validate_snowflake("after_snowflake", id))
            .transpose()?;
        let clamped_limit = limit.clamp(1, DISCORD_MAX_FETCH_LIMIT);

        let mut url = format!(
            "{}/channels/{channel_id}/messages?limit={clamped_limit}",
            self.base_url
        );
        if let Some(after_id) = after {
            url.push_str("&after=");
            url.push_str(after_id);
        }

        let (_, body) = Self::execute_request(
            self.http.get(url).header(AUTHORIZATION, auth_header),
            token,
            "request failed",
            "failed to read response body",
        )
        .await?;

        let raw_messages: Vec<RawDiscordMessage> =
            serde_json::from_str(&body).map_err(|err| DiscordPassiveError::Ambiguous {
                message: sanitize_error_text(
                    &format!("invalid Discord message list JSON: {err}"),
                    token,
                ),
            })?;

        let mut messages: Vec<DiscordPassiveMessage> = raw_messages
            .into_iter()
            .map(|raw| raw.into_passive_message(channel_id))
            .collect();
        messages.sort_by(|a, b| compare_snowflakes(&a.id, &b.id));
        Ok(messages)
    }

    /// Sends a strictly human-confirmed reply to `channel_id` with `allowed_mentions: { parse: [] }`
    /// and optional `message_reference: { message_id }`.
    ///
    /// Never called automatically by passive sweeps. Callers must treat
    /// [`DiscordPassiveError::Ambiguous`] as uncertain delivery and must not auto-retry.
    pub async fn post_confirmed_reply(
        &self,
        token: &str,
        channel_id: &str,
        reply_to_message_id: Option<&str>,
        content: &str,
    ) -> Result<DiscordPostedMessage, DiscordPassiveError> {
        let auth_header = build_bot_auth_header(token)?;
        let channel_id = validate_snowflake("channel_id", channel_id)?;
        let reply_to = reply_to_message_id
            .map(|id| validate_snowflake("reply_to_message_id", id))
            .transpose()?;

        if content.trim().is_empty() {
            return Err(DiscordPassiveError::InvalidInput {
                field: "content",
                message: "must not be empty".to_owned(),
            });
        }
        if content.chars().count() > DISCORD_MAX_MESSAGE_CHARS {
            return Err(DiscordPassiveError::InvalidInput {
                field: "content",
                message: format!("must be at most {DISCORD_MAX_MESSAGE_CHARS} Unicode characters"),
            });
        }

        let mut payload = json!({
            "content": content,
            "allowed_mentions": { "parse": [] },
        });
        if let Some(message_id) = reply_to {
            payload["message_reference"] = json!({ "message_id": message_id });
        }

        let url = format!("{}/channels/{channel_id}/messages", self.base_url);
        let (status, body) = Self::execute_request(
            self.http
                .post(url)
                .header(AUTHORIZATION, auth_header)
                .json(&payload),
            token,
            "post failed",
            "failed to read post response",
        )
        .await?;

        let raw: RawPostedMessage =
            serde_json::from_str(&body).map_err(|err| DiscordPassiveError::Ambiguous {
                message: sanitize_error_text(
                    &format!(
                        "Discord accepted reply (HTTP {}) but returned invalid JSON: {err}",
                        status.as_u16()
                    ),
                    token,
                ),
            })?;

        if raw.id.trim().is_empty() {
            return Err(DiscordPassiveError::Ambiguous {
                message: format!(
                    "Discord accepted reply (HTTP {}) without a message id",
                    status.as_u16()
                ),
            });
        }

        Ok(DiscordPostedMessage {
            id: raw.id,
            channel_id: if raw.channel_id.is_empty() {
                channel_id.to_owned()
            } else {
                raw.channel_id
            },
            timestamp: raw.timestamp,
        })
    }
}
