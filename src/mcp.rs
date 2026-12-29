use crate::{env, jobs};
use std::thread;
fn tools() -> Value {
    if env::disabled() {
        return json!([]);
    }
    json!([
    {"name":"run_command","description":"Execute a shell command in Termux. Always pass the absolute workspace cwd. On timeout continue in background and use check_command with the returned job_id.","inputSchema":{"type":"object","required":["command","cwd"],"properties":{
    "command":{"type":"string"},"cwd":{"type":"string"},"timeout_seconds":{"type":"number","minimum":1,"maximum":240,"default":30},"background":{"type":"boolean","default":false},"env":{"type":"object","additionalProperties":{"type":"string"}}}}},
    {"name":"check_command","description":"Read new output, wait or stop a background job. Omit job_id to list jobs.","inputSchema":{"type":"object","properties":{
    "job_id":{"type":"integer"},"wait_seconds":{"type":"number","minimum":0,"maximum":240,"default":15},"pattern":{"type":"string","description":"Case-insensitive literal alternatives separated by |"},"stop":{"type":"boolean","default":false},"full_output":{"type":"boolean","default":false}}}}
    ])
}
use serde_json::{Value, json};
use std::io::{self, BufRead, Write};

fn respond(request: Value, manager: &jobs::Manager) -> Option<Value> {
    let id = request.get("id")?;
    let result = match request["method"].as_str() {
        Some("initialize") => {
            let version = request["params"]["protocolVersion"]
                .as_str()
                .filter(|v| matches!(*v, "2025-03-26" | "2025-06-18" | "2025-11-25"))
                .unwrap_or("2024-11-05");
            json!({"protocolVersion": version, "capabilities": {"tools": {}},
                "serverInfo": {"name": "termuxrun", "version": env!("CARGO_PKG_VERSION")}})
        }
        Some("ping") => json!({}),
        Some("tools/list") => json!({"tools": tools()}),
        Some("tools/call") => {
            let params = &request["params"];
            let (body, error) = if env::disabled() {
                (
                    json!({"error":"termuxrun is disabled inside ZeroChat ACP sessions; use the zerochat MCP server tools instead."}),
                    true,
                )
            } else {
                match jobs::call(
                    manager,
                    params["name"].as_str().unwrap_or(""),
                    &params["arguments"],
                ) {
                    Ok(value) => (value, false),
                    Err(e) => (json!({"error":e.to_string()}), true),
                }
            };
            json!({"isError":error,"content":[{"type":"text","text":body.to_string()}]})
        }
        _ => {
            return Some(json!({"jsonrpc":"2.0", "id":id,
            "error":{"code":-32601, "message":"Method not found"}}));
        }
    };
    Some(json!({"jsonrpc":"2.0", "id":id, "result":result}))
}

fn send(v: Value) -> io::Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{v}")?;
    out.flush()
}
pub fn serve() -> io::Result<()> {
    let manager = jobs::Manager::default();
    let mut workers: Vec<thread::JoinHandle<()>> = Vec::new();
    let result = (|| -> io::Result<()> {
        for line in io::stdin().lock().lines() {
            let req: Value = match serde_json::from_str(&line?) {
                Ok(v) => v,
                Err(_) => {
                    send(
                        json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}}),
                    )?;
                    continue;
                }
            };
            if req["method"] == "tools/call" && !env::disabled() && req.get("id").is_some() {
                workers.retain(|w| !w.is_finished());
                if workers.len() >= 64 {
                    send(
                        json!({"jsonrpc":"2.0","id":req["id"],"error":{"code":-32000,"message":"Too many requests"}}),
                    )?;
                    continue;
                }
                let m = manager.clone();
                workers.push(thread::Builder::new().spawn(move || {
                    if let Some(v) = respond(req, &m) {
                        let _ = send(v);
                    }
                })?);
            } else if let Some(v) = respond(req, &manager) {
                send(v)?;
            }
        }
        Ok(())
    })();
    manager.lock().unwrap().close();
    for worker in workers {
        let _ = worker.join();
    }
    result
}
