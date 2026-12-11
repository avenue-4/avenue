//! `av_qa mcp`: the MCP server (stdio). One tool, `execute`, runs a script (crate `script`) with the engine's
//! sessions behind it; the resources are the API's declarations (`av_qa://api.d.ts`) and the running sessions
//! (`av_qa://sessions`).

use std::sync::Arc;
use std::time::Duration;

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ErrorData, Implementation, JsonObject,
    ListResourcesResult, ListToolsResult, PaginatedRequestParams, ReadResourceRequestParams, ReadResourceResponse,
    ReadResourceResult, Resource, ResourceContents, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{ServerHandler, ServiceExt};
use serde_json::{Value, json};

use crate::engine::Engine;
use crate::script::{Limits, Outcome};

pub const TOOL: &str = "execute";
pub const API_URI: &str = "av-qa://api.d.ts";
pub const SESSIONS_URI: &str = "av-qa://sessions";

/// The stack of the thread a script runs on: the interpreter recurses, and a game call may hold deep frames.
const SCRIPT_STACK: usize = 32 << 20;

/// The MCP face of an engine.
#[derive(Clone)]
pub struct Server {
    engine: Arc<Engine>,
}

impl Server {
    pub fn new(engine: Arc<Engine>) -> Server {
        Server { engine }
    }

    fn tool() -> Tool {
        let schema = json!({
            "type": "object",
            "properties": {
                "code": { "type": "string", "description": "The TypeScript script. Its return value (or last expression) is the answer." },
                "session": { "type": "string", "description": "The session behind the `game` global (default \"default\"); it stays alive between calls." },
                "timeoutSec": { "type": "number", "description": "Time limit of this script in seconds (default 600, at most 3600)." },
            },
            "required": ["code"],
        });
        let Value::Object(schema) = schema else { unreachable!("a JSON object literal") };
        Tool::new(TOOL, crate::api::summary(), Arc::new(schema))
    }

    /// Runs one script on its own thread and waits for it without blocking the server.
    async fn execute(&self, args: &JsonObject) -> Result<Outcome, String> {
        let code = args.get("code").and_then(Value::as_str).ok_or("execute needs `code` (the script)")?.to_string();
        let session = args.get("session").and_then(Value::as_str).unwrap_or("default").to_string();
        let mut limits = Limits::default();
        if let Some(t) = args.get("timeoutSec").and_then(Value::as_f64) {
            limits.timeout = Duration::from_secs_f64(t.clamp(1.0, 3600.0));
        }
        let engine = self.engine.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        std::thread::Builder::new()
            .name("av-qa-script".into())
            .stack_size(SCRIPT_STACK)
            .spawn(move || {
                let _ = tx.send(engine.execute(&code, &session, &limits));
            })
            .map_err(|e| format!("cannot start the script thread: {e}"))?;
        rx.await.map_err(|_| "the script thread died".to_string())
    }
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().enable_resources().build())
            .with_server_info(Implementation::new("av-qa", env!("CARGO_PKG_VERSION")))
            .with_instructions(
                "Avenue QA: reproduce a game bug, look at the state, test the fix and record the reproduction as an \
                 e2e test, all through `execute` scripts. Read av-qa://api.d.ts first.",
            )
    }

    #[expect(clippy::unused_async_trait_impl, reason = "the handler's methods are futures; this one is ready at once")]
    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(vec![Server::tool()]))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        if request.name != TOOL {
            return Ok(CallToolResult::error(vec![ContentBlock::text(format!(
                "no tool {:?}: only execute",
                request.name
            ))])
            .into());
        }
        let args = request.arguments.unwrap_or_default();
        let result = match self.execute(&args).await {
            Ok(outcome) => {
                let text = outcome.render(Limits::default().max_output);
                if outcome.ok {
                    CallToolResult::success(vec![ContentBlock::text(text)])
                } else {
                    CallToolResult::error(vec![ContentBlock::text(text)])
                }
            }
            Err(e) => CallToolResult::error(vec![ContentBlock::text(e)]),
        };
        Ok(result.into())
    }

    #[expect(clippy::unused_async_trait_impl, reason = "the handler's methods are futures; this one is ready at once")]
    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        Ok(ListResourcesResult::with_all_items(vec![
            Resource::new(API_URI, "api.d.ts")
                .with_description("The TypeScript declarations of every global an execute script has."),
            Resource::new(SESSIONS_URI, "sessions")
                .with_description("The running sessions and live games (also qa.sessions() in a script)."),
        ]))
    }

    #[expect(clippy::unused_async_trait_impl, reason = "the handler's methods are futures; this one is ready at once")]
    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        let text = match request.uri.as_str() {
            API_URI => crate::api::API_DTS.to_string(),
            SESSIONS_URI => serde_json::to_string_pretty(&self.engine.sessions()).unwrap_or_default(),
            other => return Err(ErrorData::resource_not_found(format!("no resource {other}"), None)),
        };
        Ok(ReadResourceResult::new(vec![ResourceContents::text(text, request.uri)]).into())
    }
}

/// Serves MCP on stdin and stdout until the client goes away.
pub fn serve_stdio(engine: Arc<Engine>) -> Result<(), String> {
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().map_err(|e| e.to_string())?;
    rt.block_on(async move {
        let running = Server::new(engine).serve(rmcp::transport::stdio()).await.map_err(|e| e.to_string())?;
        running.waiting().await.map_err(|e| e.to_string())?;
        Ok(())
    })
}
