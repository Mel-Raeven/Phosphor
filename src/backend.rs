//! Drives the `claude` CLI in headless stream-json mode.

use std::process::Stdio;

use serde_json::{json, Value};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    sync::mpsc::{unbounded_channel, UnboundedSender},
};

use crate::app::AppEvent;

pub enum BackendMsg {
    Json(Value),
    Stderr(String),
    Exited,
}

pub struct BackendEvent {
    pub generation: u64,
    pub msg: BackendMsg,
}

pub struct SpawnOpts {
    pub model: Option<String>,
    pub mode: &'static str,
    pub resume: Option<String>,
    pub prompt_tool: bool,
}

pub struct Backend {
    child: Child,
    writer: UnboundedSender<String>,
}

impl Backend {
    pub fn spawn(opts: &SpawnOpts, generation: u64, tx: UnboundedSender<AppEvent>) -> anyhow::Result<Self> {
        let bin = std::env::var("PHOSPHOR_CLAUDE_BIN").unwrap_or_else(|_| "claude".into());
        let mut cmd = Command::new(bin);
        cmd.args([
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--permission-mode",
            opts.mode,
        ]);
        if let Some(m) = &opts.model {
            cmd.args(["--model", m]);
        }
        if let Some(r) = &opts.resume {
            cmd.args(["--resume", r]);
        }
        if opts.prompt_tool {
            cmd.args(["--permission-prompt-tool", "stdio"]);
        }
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut child = cmd.spawn()?;
        let mut stdin = child.stdin.take().expect("stdin");
        let stdout = child.stdout.take().expect("stdout");
        let stderr = child.stderr.take().expect("stderr");

        let send = move |tx: &UnboundedSender<AppEvent>, msg| {
            let _ = tx.send(AppEvent::Backend(BackendEvent { generation, msg }));
        };

        let tx_out = tx.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if line.trim().is_empty() {
                    continue;
                }
                match serde_json::from_str::<Value>(&line) {
                    Ok(v) => send(&tx_out, BackendMsg::Json(v)),
                    Err(_) => send(&tx_out, BackendMsg::Stderr(line)),
                }
            }
            send(&tx_out, BackendMsg::Exited);
        });

        let tx_err = tx.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                send(&tx_err, BackendMsg::Stderr(line));
            }
        });

        let (wtx, mut wrx) = unbounded_channel::<String>();
        tokio::spawn(async move {
            while let Some(mut s) = wrx.recv().await {
                s.push('\n');
                if stdin.write_all(s.as_bytes()).await.is_err() {
                    break;
                }
                let _ = stdin.flush().await;
            }
        });

        let b = Self { child, writer: wtx };
        if opts.prompt_tool {
            b.send(json!({
                "type": "control_request",
                "request_id": "init-1",
                "request": { "subtype": "initialize", "hooks": null }
            }));
        }
        Ok(b)
    }

    pub fn send(&self, v: Value) {
        let _ = self.writer.send(v.to_string());
    }

    pub fn send_user(&self, text: &str, images: &[crate::clipboard::Image]) {
        let mut content: Vec<Value> = images
            .iter()
            .map(|img| {
                json!({
                    "type": "image",
                    "source": { "type": "base64", "media_type": img.media, "data": crate::util::base64(&img.data) }
                })
            })
            .collect();
        content.push(json!({ "type": "text", "text": text }));
        self.send(json!({
            "type": "user",
            "message": { "role": "user", "content": content },
            "parent_tool_use_id": null
        }));
    }

    pub fn interrupt(&self, id: u64) {
        self.send(json!({
            "type": "control_request",
            "request_id": format!("int-{id}"),
            "request": { "subtype": "interrupt" }
        }));
    }

    pub fn permission(&self, request_id: &str, allow: bool, input: &Value) {
        let response = if allow {
            json!({ "behavior": "allow", "updatedInput": input })
        } else {
            json!({ "behavior": "deny", "message": "The user denied this action in phosphor." })
        };
        self.send(json!({
            "type": "control_response",
            "response": { "subtype": "success", "request_id": request_id, "response": response }
        }));
    }

    pub fn control_success(&self, request_id: &str, response: Value) {
        self.send(json!({
            "type": "control_response",
            "response": { "subtype": "success", "request_id": request_id, "response": response }
        }));
    }

    /// Change the permission mode of the running process (no restart).
    pub fn set_mode_live(&self, id: u64, mode: &str) {
        self.send(json!({
            "type": "control_request",
            "request_id": format!("mode-{id}"),
            "request": { "subtype": "set_permission_mode", "mode": mode }
        }));
    }

    pub fn control_error(&self, request_id: &str, msg: &str) {
        self.send(json!({
            "type": "control_response",
            "response": { "subtype": "error", "request_id": request_id, "error": msg }
        }));
    }

    pub fn kill(&mut self) {
        let _ = self.child.start_kill();
    }
}
