use serde_json::Value;
use std::io::Write;
use std::process::{Command, Stdio};

#[test]
fn zerochat_handshake_and_eof() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_termuxrun"))
        .arg("mcp")
        .env("AGY_ZEROCHAT_ACP", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":2,"method":"tools/list"}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"run_command"}}
{"jsonrpc":"2.0","id":4,"method":"unknown"}
"#).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let replies: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(replies.len(), 4);
    assert_eq!(replies[0]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(replies[1]["result"]["tools"], serde_json::json!([]));
    assert_eq!(replies[2]["result"]["isError"], true);
    assert_eq!(replies[3]["error"]["code"], -32601);
}

use serde_json::json;
use std::io::{BufRead, BufReader};
use std::process::{Child, ChildStdout};
struct Server(Child, BufReader<ChildStdout>);
impl Server {
    fn new() -> Self {
        let mut c = Command::new(env!("CARGO_BIN_EXE_termuxrun"))
            .arg("mcp")
            .env_remove("AGY_ZEROCHAT_ACP")
            .env_remove("TERMUXRUN_DISABLED")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let out = BufReader::new(c.stdout.take().unwrap());
        Self(c, out)
    }
    fn send(&mut self, id: u64, method: &str, params: Value) {
        writeln!(
            self.0.stdin.as_mut().unwrap(),
            "{}",
            json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
        )
        .unwrap();
    }
    fn receive(&mut self) -> Value {
        let mut line = String::new();
        self.1.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }
    fn call(&mut self, name: &str, args: Value, error: bool) -> Value {
        self.send(1, "tools/call", json!({"name":name,"arguments":args}));
        let r = self.receive();
        assert_eq!(r["result"]["isError"], error, "{r}");
        serde_json::from_str(r["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        self.0.wait().unwrap();
    }
}
#[test]
fn commands() {
    let mut s = Server::new();
    s.send(1, "tools/list", json!({}));
    assert_eq!(s.receive()["result"]["tools"].as_array().unwrap().len(), 2);
    let cwd = std::env::current_dir().unwrap();
    for code in [0, 7] {
        let r=s.call("run_command",json!({"command":format!("printf '%s' \"$MSG\"; echo err >&2; exit {code}"),"cwd":cwd,"env":{"MSG":"ñ"}}),false);
        assert_eq!(r["output"], "ñerr\n");
        assert_eq!(r["exit_code"], code);
        assert_eq!(r["cwd"], cwd.canonicalize().unwrap().to_str().unwrap());
    }
    s.call(
        "run_command",
        json!({"command":"true","cwd":"/non-existent/termuxrun-test"}),
        true,
    );
    let r = s.call(
        "run_command",
        json!({"command":"true","cwd":cwd,"timeout_seconds":null,"background":null,"env":null}),
        false,
    );
    assert_eq!(r["exit_code"], 0);
    let list = s.call(
        "check_command",
        json!({"job_id":null,"wait_seconds":null,"stop":null,"full_output":null,"pattern":null}),
        false,
    );
    assert!(list["jobs"].is_array());
}
#[test]
fn background_and_stop() {
    let mut s = Server::new();
    let args = json!({"command":"sleep 1.6; echo READY; sleep 60 & echo $!; wait","cwd":"/","timeout_seconds":1});
    let r = s.call("run_command", args.clone(), false);
    assert_eq!(r["returned_because"], "timeout_backgrounded");
    assert!(
        s.call("run_command", args, true)["error"]
            .as_str()
            .unwrap()
            .contains("job_id=1")
    );
    let r = s.call(
        "check_command",
        json!({"job_id":1,"pattern":"listo|ready","wait_seconds":5}),
        false,
    );
    assert_eq!(r["returned_because"], "pattern_matched");
    let r = s.call("check_command", json!({"job_id":1,"stop":true}), false);
    assert_eq!(r["status"], "completed");
}
#[test]
fn eight_jobs_and_eof() {
    let mut s = Server::new();
    for id in 1..=8 {
        s.send(id,"tools/call",json!({"name":"run_command","arguments":{"command":format!("echo $$; sleep 60 & wait # {id}"),"cwd":"/","timeout_seconds":1}}));
    }
    let mut pids = vec![];
    for _ in 0..8 {
        let r = s.receive();
        let job: Value =
            serde_json::from_str(r["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(job["status"], "running");
        pids.push(
            job["output"]
                .as_str()
                .unwrap()
                .trim()
                .parse::<i32>()
                .unwrap(),
        );
    }
    s.call("run_command", json!({"command":"true","cwd":"/"}), true);
    s.call("check_command", json!({"job_id":1,"stop":true}), false);
    s.call("run_command", json!({"command":"true","cwd":"/"}), false);
    drop(s);
    for pid in pids {
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
    }
}
