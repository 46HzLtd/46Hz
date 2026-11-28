//! MCP wire shapes (spec-api §8) for the OpenAPI document. The transport
//! itself is JSON-RPC 2.0 and is built from `serde_json::Value`s in
//! [`crate::mcp`].

use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;

/// A JSON-RPC 2.0 request or notification (`id` absent). Batches are not supported.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct JsonRpcRequest {
    /// `2.0` (not validated).
    pub jsonrpc: String,
    /// String or number; absent for notifications.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Value>,
    /// `initialize`, `ping`, `tools/list`, `tools/call`, `resources/list`,
    /// `resources/read`, `resources/templates/list`, `prompts/list`,
    /// `prompts/get`, `logging/setLevel`, `completion/complete`, `notifications/*`.
    pub method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

/// JSON-RPC error codes: -32700 parse (HTTP 400), -32600 invalid request
/// (400), -32602 invalid params (400; 200 for `prompts/get`), -32601 unknown
/// method (404), -32000 server error (200), -32001 unauthorized (401),
/// -32003 forbidden (403).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct JsonRpcError {
    pub code: i64,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct JsonRpcResponse {
    pub jsonrpc: String,
    /// The request id (`null` when it had none or could not be parsed).
    pub id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<JsonRpcError>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct McpServerInfo {
    /// `46hz-mcp-server`.
    pub name: String,
    /// Live `brandVersion`.
    pub version: String,
    /// `2024-11-05`.
    pub protocol_version: String,
}

/// `GET /api/v1/mcp` without `Accept: text/event-stream`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct McpDiscovery {
    pub jsonrpc: String,
    pub server: McpServerInfo,
    pub capabilities: Value,
    /// `{name, description, inputSchema}` per tool.
    pub tools: Vec<Value>,
    /// `{uri, name, description, mimeType}` per resource.
    pub resources: Vec<Value>,
    pub prompts: Vec<Value>,
}
