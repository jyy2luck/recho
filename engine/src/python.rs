use crate::{
    script_console::{CONSOLE_LIMIT, ERROR_LIMIT, ScriptLog, TRUNCATED},
    wire::{Error, RequestData, ResponseData, Result},
};
use serde_json::{Value, json};
use std::{
    process::Stdio,
    sync::{Arc, Mutex, Once},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::{Notify, Semaphore},
};

const OUTPUT_LIMIT: usize = 40 * 1024 * 1024;
const WORKER_IDLE: Duration = Duration::from_secs(120);
const WORKER_LIMIT: usize = 4;
const WORKER_MAX_CALLS: usize = 256;

pub(crate) struct WorkerPool {
    available: Semaphore,
    returned: Notify,
    idle: Arc<Mutex<Vec<Worker>>>,
    reaper: Once,
}

impl Default for WorkerPool {
    fn default() -> Self {
        Self {
            available: Semaphore::new(WORKER_LIMIT),
            returned: Notify::new(),
            idle: Arc::default(),
            reaper: Once::new(),
        }
    }
}

struct Worker {
    executable: String,
    rule: String,
    value_id: Option<String>,
    phase: &'static str,
    source: String,
    child: Child,
    input: ChildStdin,
    output: ChildStdout,
    last_used: Instant,
    calls: usize,
}

#[derive(Clone, Copy)]
pub(crate) struct RuleHook<'a> {
    pub after: bool,
    pub id: &'a str,
    pub value_id: Option<&'a str>,
    pub pool: &'a WorkerPool,
    pub reuse: bool,
}

#[derive(serde::Serialize)]
struct HookInput<'a> {
    after: bool,
    source: &'a str,
    request: &'a RequestData,
    response: Option<&'a ResponseData>,
    shared: &'a Value,
}

#[derive(serde::Deserialize)]
struct HookOutput {
    request: RequestData,
    response: Option<ResponseData>,
    shared: Value,
}

impl WorkerPool {
    pub(crate) fn close(&self) {
        self.available.close();
        self.idle.lock().unwrap().clear();
    }

    async fn exchange(
        &self,
        executable: &str,
        rule: RuleHook<'_>,
        phase: &'static str,
        source: &str,
        payload: impl FnOnce() -> Result<Vec<u8>>,
        log: &ScriptLog,
    ) -> Result<(u8, Vec<u8>, String)> {
        self.reaper.call_once(|| {
            let idle = Arc::downgrade(&self.idle);
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    let Some(idle) = idle.upgrade() else { break };
                    idle.lock()
                        .unwrap()
                        .retain(|worker| worker.last_used.elapsed() < WORKER_IDLE);
                }
            });
        });
        log.stage("input");
        let payload = payload()?;
        let matches = |worker: &Worker| {
            worker.executable == executable
                && worker.rule == rule.id
                && worker.value_id.as_deref() == rule.value_id
                && worker.phase == phase
                && worker.source == source
                && worker.last_used.elapsed() < WORKER_IDLE
        };
        // Give a busy worker a brief chance to return before starting another interpreter.
        let returned = self.returned.notified();
        if self.available.available_permits() < WORKER_LIMIT - 1
            && !self.idle.lock().unwrap().iter().any(matches)
        {
            log.stage("wait for worker");
            let _ = tokio::time::timeout(Duration::from_millis(15), returned).await;
        }
        let (mut matching, replaced) = {
            let mut idle = self.idle.lock().unwrap();
            if let Some(index) = idle.iter().position(matches) {
                (Some(idle.swap_remove(index)), None)
            } else {
                let replaced = (idle.len() > self.available.available_permits())
                    .then(|| idle.pop())
                    .flatten();
                (None, replaced)
            }
        };
        if let Some(mut replaced) = replaced {
            let _ = replaced.child.kill().await;
        }
        if let Some(worker) = &mut matching
            && worker.child.try_wait()?.is_some()
        {
            matching = None;
        }
        let mut worker = match matching {
            Some(worker) => {
                log.stage("reused worker");
                worker
            }
            None => {
                log.stage("startup");
                let mut child = start(executable, true)?;
                Worker {
                    executable: executable.into(),
                    rule: rule.id.into(),
                    value_id: rule.value_id.map(str::to_owned),
                    phase,
                    source: source.into(),
                    input: child.stdin.take().unwrap(),
                    output: child.stdout.take().unwrap(),
                    child,
                    last_used: Instant::now(),
                    calls: 0,
                }
            }
        };
        worker.input.write_all(&payload).await?;
        worker.input.write_all(b"\n").await?;
        let mut header = [0u8; 6];
        let mut errors = Vec::new();
        let output = loop {
            worker.output.read_exact(&mut header).await?;
            let len = u32::from_le_bytes(header[1..5].try_into().unwrap()) as usize;
            if len == 0 && (4..=6).contains(&header[0]) {
                log.stage(match header[0] {
                    4 => "load script",
                    5 => "hook",
                    _ => "encode",
                });
            } else if header[0] == 3 && len > 0 && len <= CONSOLE_LIMIT - errors.len() {
                let start = errors.len();
                errors.resize(start + len, 0);
                worker.output.read_exact(&mut errors[start..]).await?;
                log.write(&errors[start..]);
            } else if matches!(header[0], 0..=2 | 7) && len <= OUTPUT_LIMIT {
                let mut output = vec![0; len];
                worker.output.read_exact(&mut output).await?;
                break output;
            } else {
                return Err(Error::bad("Invalid Python worker response"));
            }
        };
        worker.calls += 1;
        if header[0] == 0 && worker.calls < WORKER_MAX_CALLS {
            worker.last_used = Instant::now();
            let mut idle = self.idle.lock().unwrap();
            if !self.available.is_closed() {
                idle.push(worker);
                self.returned.notify_waiters();
            }
        }
        let truncated = header[5] != 0;
        if truncated {
            log.write(TRUNCATED.as_bytes());
        }
        Ok((header[0], output, console(&errors, truncated)))
    }
}

pub fn default_executable() -> &'static str {
    if cfg!(windows) {
        "python"
    } else {
        "/usr/bin/python3"
    }
}
pub fn validate(source: &str) -> Result<()> {
    if source.trim().is_empty() || source.len() > 1024 * 1024 {
        return Err(Error::bad("Python source must contain 1–1048576 bytes"));
    }
    Ok(())
}
async fn collect(
    mut pipe: impl AsyncRead + Unpin,
    limit: usize,
    log: Option<&ScriptLog>,
) -> std::io::Result<(Vec<u8>, bool)> {
    let mut result = Vec::new();
    let mut truncated = false;
    let mut buffer = [0; 8192];
    loop {
        let count = pipe.read(&mut buffer).await?;
        if count == 0 {
            return Ok((result, truncated));
        }
        let retain = count.min(limit.saturating_sub(result.len()));
        result.extend_from_slice(&buffer[..retain]);
        if let Some(log) = log {
            log.write(&buffer[..retain]);
        }
        truncated |= retain < count;
    }
}

fn start(executable: &str, reuse: bool) -> Result<Child> {
    let mut command = Command::new(executable);
    #[cfg(windows)]
    command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    command
        .env("PYTHONIOENCODING", "utf-8")
        .args(["-u", "-c", include_str!("python_bridge.py")])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(if reuse { Stdio::null() } else { Stdio::piped() })
        .kill_on_drop(true);
    if reuse {
        command.arg("--recho-worker");
    }
    command.spawn().map_err(|error| Error::bad(format!("Cannot start Python {executable}: {error}. Select a Python 3 executable in script settings.")))
}

fn console(errors: &[u8], truncated: bool) -> String {
    let mut errors = String::from_utf8_lossy(errors).into_owned();
    if truncated {
        errors.push_str(TRUNCATED);
    }
    errors
}

pub async fn execute(
    executable: &str,
    source: &str,
    request: &RequestData,
    response: Option<&ResponseData>,
    shared: &Value,
    timeout: u64,
) -> Result<(RequestData, Option<ResponseData>, Value)> {
    execute_for_rule(None, executable, source, request, response, shared, timeout).await
}

pub(crate) async fn execute_for_rule(
    rule: Option<RuleHook<'_>>,
    executable: &str,
    source: &str,
    request: &RequestData,
    response: Option<&ResponseData>,
    shared: &Value,
    timeout: u64,
) -> Result<(RequestData, Option<ResponseData>, Value)> {
    if cfg!(any(target_os = "android", target_os = "ios")) {
        return Err(Error::new(
            501,
            "Mobile builds do not include a Python interpreter; use JavaScript or run this script on desktop",
        ));
    }
    validate(source)?;
    let executable = if executable.is_empty() {
        default_executable()
    } else {
        executable
    };
    let payload = || {
        Ok(serde_json::to_vec(&HookInput {
            after: rule.is_some_and(|r| r.after),
            source,
            request,
            response,
            shared,
        })?)
    };
    let phase = match (rule.is_some_and(|r| r.after), response.is_some()) {
        (true, true) => "afterResponse",
        (true, false) => "afterRequest",
        (false, true) => "response",
        (false, false) => "request",
    };
    let log = ScriptLog::new(
        &request.url,
        phase,
        rule.map(|rule| rule.id),
        rule.and_then(|rule| rule.value_id),
    );
    let mut failure = None;
    let result = tokio::time::timeout(Duration::from_millis(timeout.max(1)), async {
        let _slot = match rule {
            Some(rule) => Some(rule.pool.available.acquire().await.map_err(Error::bad)?),
            None => None,
        };
        let (output, errors) = if let Some(hook) = rule.filter(|r| r.reuse) {
            let (status, output, errors) = hook
                .pool
                .exchange(executable, hook, phase, source, payload, &log)
                .await?;
            match status {
                0 => (output, errors),
                1 | 7 => {
                    let traceback = String::from_utf8_lossy(&output);
                    let message = format!("Python hook failed: {errors}{traceback}");
                    let error = if status == 7 {
                        Error::bad(message)
                    } else {
                        Error::script_failure(message)
                    };
                    failure = Some(traceback.into_owned());
                    return Err(error);
                }
                _ => return Err(Error::new(413, "Python hook output exceeds 40 MiB")),
            }
        } else {
            log.stage("startup");
            let mut child = start(executable, false)?;
            let mut input = child.stdin.take().unwrap();
            let output = child.stdout.take().unwrap();
            let errors = child.stderr.take().unwrap();
            let payload = payload()?;
            log.stage("single-use process");
            let write = async move {
                input.write_all(&payload).await?;
                input.shutdown().await?;
                drop(input);
                Ok::<(), std::io::Error>(())
            };
            let (write, output, errors, status) = tokio::join!(
                write,
                collect(output, OUTPUT_LIMIT, None),
                collect(errors, CONSOLE_LIMIT, Some(&log)),
                child.wait()
            );
            let (errors, truncated) = errors?;
            if truncated {
                log.write(TRUNCATED.as_bytes());
            }
            let errors = console(&errors, truncated);
            let (output, truncated) = output?;
            let status = status?;
            if !status.success() {
                let start = output.len().saturating_sub(ERROR_LIMIT);
                if !output.is_empty() {
                    failure = Some(String::from_utf8_lossy(&output[start..]).into_owned());
                }
                let message = format!(
                    "Python hook failed: {errors}{}",
                    failure.as_deref().unwrap_or("")
                );
                return Err(if status.code() == Some(1) && failure.is_some() {
                    Error::script_failure(message)
                } else {
                    Error::bad(message)
                });
            }
            write?;
            if truncated {
                return Err(Error::new(413, "Python hook output exceeds 40 MiB"));
            }
            (output, errors)
        };
        log.stage("output");
        let value: HookOutput = serde_json::from_slice(&output)
            .map_err(|error| Error::bad(format!("Invalid Python hook output: {error}")))?;
        let request = value.request.validate()?;
        let response = value
            .response
            .map(|edited| {
                if response.is_some_and(|r| r.status == 101) {
                    edited.validate_for_upgrade()
                } else {
                    edited.validate()
                }
            })
            .transpose()?;
        let mut shared = value.shared;
        shared["_console"] = json!(errors);
        Ok((request, response, shared))
    })
    .await;
    match result {
        Ok(Ok(result)) => Ok(result),
        Ok(Err(error)) => {
            log.fail(failure.as_deref().unwrap_or(&error.message));
            Err(error)
        }
        Err(_) => Err(log.timeout(format!("Python hook timed out after {timeout} ms"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn python_logs_are_visible_before_the_hook_exits() {
        let directory = tempfile::tempdir().unwrap();
        for reuse in [false, true] {
            let release = directory.path().join(reuse.to_string());
            let path = serde_json::to_string(release.to_str().unwrap()).unwrap();
            let value_id = format!("stream-test-{reuse}");
            let script_id = value_id.clone();
            let pending = tokio::spawn(async move {
                let pool = WorkerPool::default();
                let source = format!(
                    "import os, time\nprint('调试输出')\nwhile not os.path.exists({path}): time.sleep(0.01)\nprint('x' * 80_000)\nraise ValueError('stream failure')"
                );
                execute_for_rule(
                    Some(RuleHook {
                        after: false,
                        id: "stream-test",
                        value_id: Some(&script_id),
                        pool: &pool,
                        reuse,
                    }),
                    "",
                    &source,
                    &RequestData {
                        method: "GET".into(),
                        url: "http://example.test/live".into(),
                        headers: Default::default(),
                        body: None,
                        binary_body: None,
                    },
                    None,
                    &Value::Null,
                    5000,
                )
                .await
            });
            tokio::time::timeout(Duration::from_secs(4), async {
                loop {
                    let logs = crate::script_console::logs(None, Some(&value_id), None);
                    if logs["logs"][0]["text"] == "调试输出\n" {
                        assert_eq!(logs["logs"][0]["ruleId"], "stream-test");
                        assert_eq!(logs["logs"][0]["phase"], "request");
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
            assert!(!pending.is_finished());
            std::fs::write(release, []).unwrap();
            assert!(pending.await.unwrap().is_err());
            let logs = crate::script_console::logs(None, Some(&value_id), None);
            assert_eq!(logs["logs"][0]["error"], true);
            let output = logs["logs"][0]["text"].as_str().unwrap();
            assert!(output.starts_with("调试输出\n"));
            assert!(output.contains("[Console truncated at 64 KiB]\nTraceback"));
            assert!(output.contains("ValueError: stream failure"));
        }
    }

    #[tokio::test]
    async fn reused_worker_refreshes_namespace_and_retires_after_errors() {
        let pool = WorkerPool::default();
        let source = "
import builtins, time
assert 'counter' not in globals()
counter = 1
def onRequest(context, request):
    if request.path == '/raise':
        raise ValueError('worker traceback')
    if request.path == '/sleep':
        time.sleep(5)
    assert not __import__('sys').stdin.read()
    builtins.recho_test_count = getattr(builtins, 'recho_test_count', 0) + counter
    print('call', builtins.recho_test_count)
    return request
";
        let invoke = |path, timeout| {
            let pool = &pool;
            async move {
                execute_for_rule(
                    Some(RuleHook {
                        after: false,
                        id: "worker-test",
                        value_id: None,
                        pool,
                        reuse: true,
                    }),
                    "",
                    source,
                    &RequestData {
                        method: "GET".into(),
                        url: format!("http://example.test{path}"),
                        headers: Default::default(),
                        body: None,
                        binary_body: None,
                    },
                    None,
                    &Value::Null,
                    timeout,
                )
                .await
            }
        };
        for call in [1, 2] {
            assert_eq!(
                invoke("/", 5000).await.unwrap().2["_console"],
                format!("call {call}\n"),
            );
        }
        let slots = pool
            .available
            .acquire_many(WORKER_LIMIT as u32)
            .await
            .unwrap();
        let queued = invoke("/", 30).await.unwrap_err();
        assert_eq!(queued.status, 504);
        assert!(queued.message.contains("queue") && !queued.message.contains("startup"));
        drop(slots);
        let error = invoke("/raise", 5000).await.unwrap_err();
        assert!(error.message.contains("worker traceback"));
        assert_eq!(invoke("/", 5000).await.unwrap().2["_console"], "call 1\n");
        let timed_out = invoke("/sleep", 300).await.unwrap_err();
        assert_eq!(timed_out.status, 504);
        assert!(
            timed_out.message.contains("reused worker") && timed_out.message.contains("hook "),
            "{}",
            timed_out.message
        );
        assert_eq!(invoke("/", 5000).await.unwrap().2["_console"], "call 1\n");
        pool.close();
        assert!(pool.idle.lock().unwrap().is_empty());
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn python_hook_has_no_console_window() {
        let request = RequestData {
            method: "GET".into(),
            url: "http://example.test/".into(),
            headers: Default::default(),
            body: None,
            binary_body: None,
        };
        let source = "import ctypes\nwindow = ctypes.windll.kernel32.GetConsoleWindow\nwindow.restype = ctypes.c_void_p\nassert not window()\nprint('no-console')\n";
        let (_, _, shared) = execute("", source, &request, None, &Value::Null, 5000)
            .await
            .unwrap();
        assert_eq!(shared["_console"], "no-console\n");
    }

    #[tokio::test]
    async fn documented_python_hooks_shared_headers_queries_and_json() {
        let request = RequestData {
            binary_body: None,
            method: "GET".into(),
            url: "http://example.test/a?x=1&x=2&raw=%2f".into(),
            headers: Default::default(),
            body: Some("".into()),
        };
        let source = "from recho import *\ndef onRequest(context, request):\n context.shared = {'x': request.queries['x']}\n request.headers.add('X-Test', 'one')\n request.headers.add('x-test', 'two')\n return request\ndef onResponse(context, response):\n response.body.jsonify()\n response.body['x'] = context.shared['x']\n response.code = 201\n print('shared-ok')\n return response\n";
        let (request, _, shared) = execute(
            crate::python::default_executable(),
            source,
            &request,
            None,
            &Value::Null,
            5000,
        )
        .await
        .unwrap();
        assert!(request.url.ends_with("x=1&x=2&raw=%2f"));
        assert_eq!(request.headers["x-test"], json!(["one", "two"]));
        let response = ResponseData {
            binary_body: None,
            status: 200,
            headers: Default::default(),
            body: Some("{}".into()),
        };
        let (_, response, _) = execute(
            crate::python::default_executable(),
            source,
            &request,
            Some(&response),
            &shared,
            5000,
        )
        .await
        .unwrap();
        let response = response.unwrap();
        assert_eq!(response.status, 201);
        assert_eq!(
            serde_json::from_str::<Value>(response.body.as_ref().unwrap()).unwrap()["x"],
            "1"
        );
        assert!(
            crate::script_console::logs(None, None, None)
                .to_string()
                .contains("shared-ok")
        );
    }
    #[tokio::test]
    async fn python_timeout_drop_and_traceback_are_errors() {
        let request = RequestData {
            binary_body: None,
            method: "GET".into(),
            url: "http://example.test/".into(),
            headers: Default::default(),
            body: None,
        };
        for source in [
            "def onRequest(c, r): return None",
            "def onRequest(c, r): return 1/0",
        ] {
            assert!(
                execute(
                    crate::python::default_executable(),
                    source,
                    &request,
                    None,
                    &Value::Null,
                    5000
                )
                .await
                .is_err()
            );
        }
        let error = execute(
            crate::python::default_executable(),
            "while True: pass",
            &request,
            None,
            &Value::Null,
            300,
        )
        .await
        .unwrap_err();
        assert_eq!(error.status, 504);
    }
    #[tokio::test]
    async fn python_preserves_and_edits_binary_and_multipart_data() {
        let request = RequestData {
            method: "POST".into(),
            url: "http://example.test/".into(),
            headers: Default::default(),
            body: None,
            binary_body: Some(vec![0, 255, 1]),
        };
        let source = "from recho import *\ndef onRequest(c,r):\n assert r.body.isBinary\n r.body.binary(r.body.payload + b'\\x80')\n c.env['token']='saved'\n return r";
        let (request, _, shared) = execute(
            crate::python::default_executable(),
            source,
            &request,
            None,
            &json!({"_context":{"env":{"old":"one"}}}),
            5000,
        )
        .await
        .unwrap();
        assert_eq!(request.binary_body, Some(vec![0, 255, 1, 128]));
        assert_eq!(shared["_context"]["env"]["token"], "saved");
        let source = "from recho import *\ndef onRequest(c,r):\n r.headers['content-type']='multipart/form-data; boundary=local-test'\n r.body.multiparts([HttpMultipartBody.text('hello',name='field')])\n return r";
        let (request, _, _) = execute(
            crate::python::default_executable(),
            source,
            &request,
            None,
            &Value::Null,
            5000,
        )
        .await
        .unwrap();
        assert!(
            String::from_utf8(request.binary_body.clone().unwrap())
                .unwrap()
                .contains("name=\"field\"\r\n\r\nhello")
        );
        let source = "from recho import *\ndef onRequest(c,r):\n assert r.body.isMultipart\n assert r.body[0].name=='field'\n r.body[0]=HttpMultipartBody.text('changed',name='field')\n return r";
        let (request, _, _) = execute(
            crate::python::default_executable(),
            source,
            &request,
            None,
            &Value::Null,
            5000,
        )
        .await
        .unwrap();
        assert!(
            String::from_utf8(request.binary_body.unwrap())
                .unwrap()
                .contains("changed")
        );
    }
}
