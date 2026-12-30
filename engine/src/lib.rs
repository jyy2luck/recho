mod ai_inspector;
mod api_scripts;
mod application;
mod capture_filters;
mod certificates;
mod documents;
mod grpc;
mod grpc_client;
mod identity;
mod local_network;
mod mcp;
mod network_condition;
mod protocol_client;
mod python;
mod raw_client;
mod rules;
mod script_console;
mod semantic_detail;
mod server;
mod settings;
mod storage;
mod system_proxy;
mod text_rules;
mod ui_bridge;
pub mod variables;
mod websocket;
mod wire;

mod android_vpn;

pub async fn run(mcp: bool) -> Result<(), String> {
    let result = if mcp {
        mcp::run().await
    } else {
        server::run().await
    };
    result.map_err(|error| error.to_string())
}

pub use server::native;
