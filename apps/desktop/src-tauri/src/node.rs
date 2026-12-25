//! The local 4eve node for one library: the CLI shipped with the app, started as a child
//! process bound to loopback, serving the library and the shared web interface, and stopped
//! when its window closes. The node is the same program the command line runs, so the desktop
//! app reads, checks and serves libraries exactly as every other 4Eve tool does.

use std::io::{BufRead, BufReader, Read};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// How long a node may take to authenticate a large release before it listens.
pub const START_TIMEOUT: Duration = Duration::from_secs(180);

/// The programs and files the app runs and serves.
#[derive(Debug, Clone)]
pub struct Tools {
    pub cli: PathBuf,
    pub web: Option<PathBuf>,
}

fn exe_name(name: &str) -> String {
    if cfg!(windows) { format!("{name}.exe") } else { name.to_owned() }
}

impl Tools {
    /// `FOUR_EVE_BIN` and `FOUR_EVE_WEB` if set; otherwise the CLI next to this program and the
    /// web interface among its resources, as installed (and as copied there by the build).
    pub fn locate(resource_dir: Option<&Path>) -> Result<Tools, String> {
        let here = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf));
        let cli = std::env::var_os("FOUR_EVE_BIN")
            .map(PathBuf::from)
            .or_else(|| here.as_ref().map(|d| d.join(exe_name("4eve"))).filter(|p| p.is_file()))
            .ok_or_else(|| "the 4eve program is missing next to the app; reinstall it, or set FOUR_EVE_BIN".to_owned())?;
        let web = std::env::var_os("FOUR_EVE_WEB")
            .map(PathBuf::from)
            .or_else(|| resource_dir.map(|d| d.join("web")))
            .or_else(|| here.map(|d| d.join("web")))
            .filter(|p| p.join("index.html").is_file());
        Ok(Tools { cli, web })
    }
}

/// A command running the CLI: machine-readable output, no console window, no inherited root.
pub fn cli_command(cli: &Path) -> Command {
    let mut cmd = Command::new(cli);
    cmd.arg("--json").env_remove("FOUR_EVE_ROOT").stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// The message of the CLI's JSON error, or the raw output.
pub fn error_message(stdout: &str, stderr: &str) -> String {
    let parsed: Option<serde_json::Value> = serde_json::from_str(stdout.trim()).ok();
    match parsed.as_ref().and_then(|v| v.get("error")) {
        Some(e) => format!("{} ({})", e["message"].as_str().unwrap_or("error"), e["code"].as_str().unwrap_or("")),
        None => {
            let text = if stderr.trim().is_empty() { stdout } else { stderr };
            text.trim().chars().take(600).collect()
        }
    }
}

/// The address a starting node reports (`"listening": "http://127.0.0.1:port"`).
pub fn listening(output: &str) -> Option<String> {
    let at = output.find("\"listening\"")?;
    let rest = &output[at + "\"listening\"".len()..];
    let start = rest.find('"')? + 1;
    let end = start + rest[start..].find('"')?;
    Some(rest[start..end].to_owned())
}

/// The library's own port when it is free (so the origin, and with it the reader's saved books
/// and notes, stays the same from one session to the next), otherwise any free one.
pub fn free_port(preferred: Option<u16>) -> Result<u16, String> {
    if let Some(port) = preferred.filter(|p| *p != 0) {
        if TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return Ok(port);
        }
    }
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
    listener.local_addr().map(|a| a.port()).map_err(|e| e.to_string())
}

/// A running node; dropping it stops the process. The node also stops by itself when this app
/// ends in any other way (a crash, a forced stop): it watches the pipe held in `parent`, which the
/// operating system closes when this process ends (`serve --stop-with-stdin`).
pub struct Node {
    child: Child,
    pub url: String,
    parent: Option<ChildStdin>,
}

impl Node {
    /// Start a node for the library at `root` (a workspace or a bundle), on `port`.
    pub fn start(tools: &Tools, root: &Path, trust: Option<&Path>, port: u16) -> Result<Node, String> {
        let mut cmd = cli_command(&tools.cli);
        cmd.arg("serve").arg("--root").arg(root).arg("--listen").arg(format!("127.0.0.1:{port}")).arg("--stop-with-stdin");
        if let Some(web) = &tools.web {
            cmd.arg("--web").arg(web);
        }
        if let Some(trust) = trust {
            cmd.arg("--trust").arg(trust);
        }
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| format!("cannot start {}: {e}", tools.cli.display()))?;
        let parent = child.stdin.take();
        let stdout = child.stdout.take().ok_or("no output from the node")?;
        let mut stderr = child.stderr.take().ok_or("no diagnostics from the node")?;
        // Both pipes are drained for the node's whole life, so it never blocks on a full pipe.
        let (err_tx, err_rx) = mpsc::channel::<String>();
        std::thread::spawn(move || {
            let mut kept = String::new();
            let mut buf = [0u8; 4096];
            while let Ok(n) = stderr.read(&mut buf) {
                if n == 0 {
                    break;
                }
                kept.push_str(&String::from_utf8_lossy(&buf[..n]));
                if kept.len() > 64 * 1024 {
                    kept.drain(..kept.len() - 32 * 1024);
                }
            }
            let _ = err_tx.send(kept);
        });
        let (tx, rx) = mpsc::channel::<Result<String, String>>();
        std::thread::spawn(move || {
            let mut text = String::new();
            let mut sent = false;
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if !sent {
                    text.push_str(&line);
                    text.push('\n');
                    if let Some(url) = listening(&text) {
                        let _ = tx.send(Ok(url));
                        sent = true;
                    }
                }
            }
            if !sent {
                let _ = tx.send(Err(text));
            }
        });
        match rx.recv_timeout(START_TIMEOUT) {
            Ok(Ok(url)) => Ok(Node { child, url, parent }),
            Ok(Err(stdout)) => {
                let _ = child.wait();
                let stderr = err_rx.recv_timeout(Duration::from_secs(5)).unwrap_or_default();
                Err(error_message(&stdout, &stderr))
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(format!("the library did not start within {} seconds", START_TIMEOUT.as_secs()))
            }
        }
    }

    #[cfg(test)]
    pub fn running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn stop(&mut self) {
        drop(self.parent.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpStream;

    /// The CLI built in this repository (`cargo build -p four_eve_cli`), or `FOUR_EVE_BIN`.
    pub(crate) fn tools() -> Tools {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("..");
        let cli = std::env::var_os("FOUR_EVE_BIN").map(PathBuf::from).unwrap_or_else(|| {
            let release = repo.join("target").join("release").join(exe_name("4eve"));
            if release.is_file() { release } else { repo.join("target").join("debug").join(exe_name("4eve")) }
        });
        assert!(cli.is_file(), "build the CLI first: cargo build -p four_eve_cli ({})", cli.display());
        let web = repo.join("apps").join("web").join("out");
        Tools { cli, web: web.join("index.html").is_file().then_some(web) }
    }

    /// A fresh demo (a workspace library, exported copies and a trusted reference).
    pub(crate) fn demo(dir: &Path) -> PathBuf {
        let workdir = dir.join("demo");
        let status = cli_command(&tools().cli).arg("demo").arg("--workdir").arg(&workdir).stdout(Stdio::null()).status().expect("demo");
        assert!(status.success());
        workdir
    }

    pub(crate) fn get(url: &str, path: &str) -> (u16, String) {
        let host = url.trim_start_matches("http://").trim_end_matches('/');
        let mut stream = TcpStream::connect(host).expect("connect");
        stream.set_read_timeout(Some(Duration::from_secs(30))).expect("timeout");
        write!(stream, "GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").expect("request");
        let mut response = String::new();
        let _ = stream.read_to_string(&mut response);
        let status = response.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
        (status, response)
    }

    #[test]
    fn the_listening_address_and_errors_are_read_from_the_cli_output() {
        assert_eq!(listening("{\n  \"listening\": \"http://127.0.0.1:5123\",\n  \"catalogs\": []\n}").as_deref(), Some("http://127.0.0.1:5123"));
        assert_eq!(listening("{\"catalogs\": []}"), None);
        assert_eq!(error_message("{\"error\": {\"code\": \"TRUST_REQUIRED\", \"message\": \"give --trust\"}}", ""), "give --trust (TRUST_REQUIRED)");
        let p = free_port(None).expect("port");
        let held = TcpListener::bind(("127.0.0.1", p)).expect("bind");
        assert_ne!(free_port(Some(p)).expect("port"), p, "a busy preferred port is not reused");
        drop(held);
        assert_eq!(free_port(Some(p)).expect("port"), p, "a free preferred port keeps the origin stable");
    }

    #[test]
    fn a_node_serves_a_library_and_the_web_interface_and_stops_with_its_owner() {
        let tmp = tempfile::tempdir().expect("tmp");
        let workdir = demo(tmp.path());
        let tools = tools();
        let port = free_port(None).expect("port");
        let mut node = Node::start(&tools, &workdir.join("library"), None, port).expect("start");
        assert_eq!(node.url, format!("http://127.0.0.1:{port}"));
        let (status, body) = get(&node.url, "/api/v1/catalogs");
        assert_eq!(status, 200, "{body}");
        assert!(body.contains("4Eve demo collection"), "{body}");
        if tools.web.is_some() {
            let (status, body) = get(&node.url, "/en/");
            assert_eq!(status, 200);
            assert!(body.contains("4Eve Library"));
        }
        assert!(node.running());
        drop(node);
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err(), "the node stopped with its owner");

        // A bundle needs a trusted reference: without one the node does not start and says why.
        let copy = workdir.join("media").join("export");
        let refused = Node::start(&tools, &copy, None, free_port(None).expect("port"));
        assert!(refused.is_err());
        let trust = workdir.join("trusted-reference").join("trust.json");
        let node = Node::start(&tools, &copy, Some(&trust), free_port(None).expect("port")).expect("bundle with reference");
        assert_eq!(get(&node.url, "/api/v1/health").0, 200);

        // If the app ends without stopping it (a crash, a forced stop), the node sees its pipe close
        // and stops by itself.
        let mut orphan = node;
        drop(orphan.parent.take());
        let end = std::time::Instant::now() + Duration::from_secs(20);
        while orphan.running() && std::time::Instant::now() < end {
            std::thread::sleep(Duration::from_millis(200));
        }
        assert!(!orphan.running(), "the node outlived the pipe to its parent");
    }
}
