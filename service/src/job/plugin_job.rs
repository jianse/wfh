//! Adapter for external background jobs executed as worker processes.
//!
//! Each attempt launches the configured executable, sends one protocol v1
//! request on stdin and reads one response from stdout. Scheduling, timeouts,
//! retries and final failure handling stay in the parent job scheduler.

use std::process::Stdio;
use std::time::Duration;

use async_trait::async_trait;
use serde::Deserialize;
use serde::Serialize;
use settings::PluginJobSpec;
use tokio::io::AsyncRead;
use tokio::io::AsyncReadExt;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tracing::info;
use uuid::Uuid;

use super::Job;
use super::JobType;
use crate::api::BizError;
use crate::api::BizResult;

const PROTOCOL_VERSION: u32 = 1;
const MAX_REQUEST_BYTES: usize = 1024 * 1024;
const MAX_STDOUT_BYTES: usize = 64 * 1024;
const MAX_STDERR_BYTES: usize = 16 * 1024;
/// Guard against a malformed `next_run_secs` overflowing date arithmetic in
/// the scheduler. A worker may still request any shorter delay.
const MAX_NEXT_RUN_SECS: u64 = 365 * 24 * 60 * 60;

pub(super) struct PluginJob {
    name: String,
    spec: PluginJobSpec,
}

impl PluginJob {
    pub(super) fn new(name: String, spec: PluginJobSpec) -> Self {
        Self { name, spec }
    }
}

/// Validate plugin configuration before the registry starts any job.
pub(super) fn validate(name: &str, spec: &PluginJobSpec) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("plugin job name must not be empty".to_owned());
    }

    let command = &spec.command;
    let metadata = std::fs::metadata(command).map_err(|err| {
        format!(
            "plugin job \"{name}\": command \"{}\" is not accessible: {err}",
            command.display()
        )
    })?;
    if !metadata.is_file() {
        return Err(format!(
            "plugin job \"{name}\": command \"{}\" is not a file",
            command.display()
        ));
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        if metadata.permissions().mode() & 0o111 == 0 {
            return Err(format!(
                "plugin job \"{name}\": command \"{}\" is not executable",
                command.display()
            ));
        }
    }

    Ok(())
}

#[derive(Serialize)]
struct PluginRequest<'a> {
    protocol: u32,
    job: &'a str,
    run_id: &'a str,
    config: &'a serde_json::Value,
}

#[derive(Deserialize)]
struct PluginResponse {
    protocol: u32,
    ok: bool,
    #[serde(default)]
    next_run_secs: Option<u64>,
    #[serde(default)]
    error: Option<String>,
}

struct CapturedOutput {
    bytes: Vec<u8>,
    truncated: bool,
}

fn plugin_error(job: &str, run_id: &str, message: impl std::fmt::Display) -> BizError {
    BizError::custom(format!("plugin job \"{job}\" (run {run_id}) {message}"))
}

fn render_stderr(captured: &CapturedOutput) -> String {
    let mut text = String::from_utf8_lossy(&captured.bytes)
        .trim_end()
        .to_owned();
    if captured.truncated {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&format!(
            "[stderr truncated after {} bytes]",
            captured.bytes.len()
        ));
    }
    text
}

async fn read_limited<R>(mut reader: R, limit: usize) -> std::io::Result<CapturedOutput>
where
    R: AsyncRead + Unpin,
{
    let mut bytes = Vec::with_capacity(limit.min(8 * 1024));
    let mut buffer = [0_u8; 8 * 1024];
    let mut truncated = false;

    loop {
        let read = reader.read(&mut buffer).await?;
        if read == 0 {
            break;
        }

        let remaining = limit.saturating_sub(bytes.len());
        let keep = read.min(remaining);
        bytes.extend_from_slice(&buffer[..keep]);
        if keep < read {
            truncated = true;
        }
    }

    Ok(CapturedOutput { bytes, truncated })
}

async fn write_request(mut stdin: tokio::process::ChildStdin, bytes: &[u8]) -> std::io::Result<()> {
    let result = stdin.write_all(bytes).await;
    let _ = stdin.shutdown().await;
    result
}

#[async_trait]
impl Job for PluginJob {
    fn name(&self) -> &str {
        &self.name
    }

    fn job_type(&self) -> JobType {
        JobType::Periodic
    }

    async fn job_body(&self) -> BizResult<Option<Duration>> {
        let run_id = Uuid::new_v4().to_string();
        let request = PluginRequest {
            protocol: PROTOCOL_VERSION,
            job: &self.name,
            run_id: &run_id,
            config: &self.spec.config,
        };
        let request_bytes = serde_json::to_vec(&request).map_err(|err| {
            plugin_error(
                &self.name,
                &run_id,
                format!("request serialization failed: {err}"),
            )
        })?;
        if request_bytes.len() > MAX_REQUEST_BYTES {
            return Err(plugin_error(
                &self.name,
                &run_id,
                format!(
                    "request is {} bytes, exceeding the {MAX_REQUEST_BYTES}-byte limit",
                    request_bytes.len()
                ),
            ));
        }

        let mut cmd = Command::new(&self.spec.command);
        cmd.args(&self.spec.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // Dropping the attempt future (timeout/shutdown) must not leave
            // the worker executable running in the background.
            .kill_on_drop(true);

        let mut child = cmd.spawn().map_err(|err| {
            plugin_error(&self.name, &run_id, format!("could not be started: {err}"))
        })?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| plugin_error(&self.name, &run_id, "stdin pipe was not available"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| plugin_error(&self.name, &run_id, "stdout pipe was not available"))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| plugin_error(&self.name, &run_id, "stderr pipe was not available"))?;

        // Read both pipes while stdin is being written. Waiting for the child
        // first could deadlock if it logs before consuming its request.
        let (write_result, stdout_result, stderr_result, status_result) = tokio::join!(
            write_request(stdin, &request_bytes),
            read_limited(stdout, MAX_STDOUT_BYTES),
            read_limited(stderr, MAX_STDERR_BYTES),
            child.wait(),
        );

        let stderr_capture = stderr_result.map_err(|err| {
            plugin_error(
                &self.name,
                &run_id,
                format!("stderr could not be read: {err}"),
            )
        })?;
        let stderr_text = render_stderr(&stderr_capture);
        if !stderr_text.is_empty() {
            info!(
                job = %self.name,
                run_id = %run_id,
                truncated = stderr_capture.truncated,
                "plugin stderr: {stderr_text}"
            );
        }

        let stdout_capture = stdout_result.map_err(|err| {
            plugin_error(
                &self.name,
                &run_id,
                format!("stdout could not be read: {err}"),
            )
        })?;
        let status = status_result.map_err(|err| {
            plugin_error(&self.name, &run_id, format!("could not be awaited: {err}"))
        })?;
        if !status.success() {
            let detail = if stderr_text.is_empty() {
                format!("exited with {status} without stderr output")
            } else {
                format!("exited with {status}: {stderr_text}")
            };
            return Err(plugin_error(&self.name, &run_id, detail));
        }
        write_result.map_err(|err| {
            plugin_error(
                &self.name,
                &run_id,
                format!("request could not be written to stdin: {err}"),
            )
        })?;
        if stdout_capture.truncated {
            return Err(plugin_error(
                &self.name,
                &run_id,
                format!("stdout exceeded the {MAX_STDOUT_BYTES}-byte limit"),
            ));
        }

        let response: PluginResponse =
            serde_json::from_slice(&stdout_capture.bytes).map_err(|err| {
                plugin_error(
                    &self.name,
                    &run_id,
                    format!("returned invalid JSON on stdout: {err}"),
                )
            })?;
        if response.protocol != PROTOCOL_VERSION {
            return Err(plugin_error(
                &self.name,
                &run_id,
                format!(
                    "returned unsupported protocol version {}",
                    response.protocol
                ),
            ));
        }
        if !response.ok {
            let message = response
                .error
                .filter(|message| !message.trim().is_empty())
                .unwrap_or_else(|| "reported failure without an error message".to_owned());
            return Err(plugin_error(
                &self.name,
                &run_id,
                format!("reported failure: {message}"),
            ));
        }
        if let Some(seconds) = response.next_run_secs
            && seconds > MAX_NEXT_RUN_SECS
        {
            return Err(plugin_error(
                &self.name,
                &run_id,
                format!(
                    "returned next_run_secs={seconds}, exceeding the {MAX_NEXT_RUN_SECS}-second limit"
                ),
            ));
        }

        Ok(response.next_run_secs.map(Duration::from_secs))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    use serde_json::json;
    use tempfile::tempdir;

    #[cfg(windows)]
    fn script_job(name: &str, script: &str, config: serde_json::Value) -> PluginJob {
        PluginJob::new(
            name.to_owned(),
            PluginJobSpec {
                command: PathBuf::from("powershell.exe"),
                args: vec![
                    "-NoLogo".to_owned(),
                    "-NoProfile".to_owned(),
                    "-NonInteractive".to_owned(),
                    "-Command".to_owned(),
                    script.to_owned(),
                ],
                config,
            },
        )
    }

    #[cfg(not(windows))]
    fn script_job(name: &str, script: &str, config: serde_json::Value) -> PluginJob {
        PluginJob::new(
            name.to_owned(),
            PluginJobSpec {
                command: PathBuf::from("sh"),
                args: vec!["-c".to_owned(), script.to_owned()],
                config,
            },
        )
    }

    fn test_job(name: &str, script: &str) -> PluginJob {
        script_job(name, script, json!({}))
    }

    /// A worker that drains stdin and writes `payload` to stdout.
    #[cfg(windows)]
    fn response_script(payload: &str) -> String {
        format!("$null = [Console]::In.ReadToEnd()\n[Console]::Out.Write('{payload}')")
    }

    #[cfg(not(windows))]
    fn response_script(payload: &str) -> String {
        format!("cat >/dev/null\nprintf '%s' '{payload}'")
    }

    #[cfg(windows)]
    fn request_echo_script() -> &'static str {
        r#"
$ErrorActionPreference = 'Stop'
$raw = [Console]::In.ReadToEnd()
$req = $raw | ConvertFrom-Json
if ($req.protocol -ne 1 -or $req.job -ne 'echo_worker' -or -not $req.run_id -or $req.config.marker -ne 'present') {
    [Console]::Error.Write('request validation failed')
    exit 3
}
[Console]::Out.Write('{"protocol":1,"ok":true,"next_run_secs":42}')
"#
    }

    #[cfg(not(windows))]
    fn request_echo_script() -> &'static str {
        r#"
raw=$(cat)
case "$raw" in
  *'"protocol":1'*'"job":"echo_worker"'*'"run_id":'*'"marker":"present"'*) ;;
  *) printf '%s' 'request validation failed' >&2; exit 3 ;;
esac
printf '%s' '{"protocol":1,"ok":true,"next_run_secs":42}'
"#
    }

    #[cfg(windows)]
    fn failing_exit_script() -> &'static str {
        r#"
$null = [Console]::In.ReadToEnd()
[Console]::Error.Write('worker exploded')
exit 7
"#
    }

    #[cfg(not(windows))]
    fn failing_exit_script() -> &'static str {
        r#"
cat >/dev/null
printf '%s' 'worker exploded' >&2
exit 7
"#
    }

    #[cfg(windows)]
    fn large_stderr_script() -> &'static str {
        r#"
$null = [Console]::In.ReadToEnd()
[Console]::Error.Write(('e' * 70000))
[Console]::Out.Write('{"protocol":1,"ok":true}')
"#
    }

    #[cfg(not(windows))]
    fn large_stderr_script() -> &'static str {
        r#"
cat >/dev/null
i=0
while [ $i -lt 700 ]; do
  printf '%0100d' 0 >&2
  i=$((i+1))
done
printf '%s' '{"protocol":1,"ok":true}'
"#
    }

    #[cfg(windows)]
    fn stdout_overflow_script() -> &'static str {
        r#"
$null = [Console]::In.ReadToEnd()
[Console]::Out.Write(('x' * 70000))
"#
    }

    #[cfg(not(windows))]
    fn stdout_overflow_script() -> &'static str {
        r#"
cat >/dev/null
i=0
while [ $i -lt 700 ]; do
  printf '%0100d' 0
  i=$((i+1))
done
"#
    }

    #[cfg(windows)]
    fn sleeping_worker_script(pid_file: &std::path::Path) -> String {
        let pid_file = pid_file.to_string_lossy().replace('\'', "''");
        format!(
            "$null = [Console]::In.ReadToEnd()\n$PID | Set-Content -LiteralPath '{pid_file}' -Encoding Ascii\nStart-Sleep -Seconds 30\n"
        )
    }

    #[cfg(not(windows))]
    fn sleeping_worker_script(pid_file: &std::path::Path) -> String {
        let pid_file = pid_file.to_string_lossy().replace('\'', "'\\''");
        format!("cat >/dev/null\necho $$ > '{pid_file}'\nsleep 30\n")
    }

    #[cfg(windows)]
    async fn wait_for_process_exit(pid: u32) {
        let script = format!(
            "$deadline = (Get-Date).AddSeconds(5)\nwhile ((Get-Date) -lt $deadline) {{\n    if (-not (Get-Process -Id {pid} -ErrorAction SilentlyContinue)) {{ exit 0 }}\n    Start-Sleep -Milliseconds 100\n}}\nexit 1\n"
        );
        let status = Command::new("powershell.exe")
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &script,
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await
            .expect("run process check");
        assert!(status.success(), "worker process {pid} is still running");
    }

    #[cfg(not(windows))]
    async fn wait_for_process_exit(pid: u32) {
        let script = format!(
            "i=0\nwhile kill -0 {pid} 2>/dev/null; do\n  i=$((i+1))\n  [ $i -ge 50 ] && exit 1\n  sleep 0.1 2>/dev/null || sleep 1\ndone\nexit 0\n"
        );
        let status = Command::new("sh")
            .args(["-c", &script])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await
            .expect("run process check");
        assert!(status.success(), "worker process {pid} is still running");
    }

    #[test]
    fn validation_rejects_empty_names_and_unusable_commands() {
        let dir = tempdir().unwrap();
        let missing = PluginJobSpec {
            command: dir.path().join("missing-worker"),
            args: Vec::new(),
            config: serde_json::Value::Null,
        };
        let message = validate("miss_worker", &missing).unwrap_err();
        assert!(message.contains("not accessible"), "{message}");

        let directory = PluginJobSpec {
            command: dir.path().to_path_buf(),
            args: Vec::new(),
            config: serde_json::Value::Null,
        };
        let message = validate("dir_worker", &directory).unwrap_err();
        assert!(message.contains("not a file"), "{message}");

        let executable = PluginJobSpec {
            command: std::env::current_exe().unwrap(),
            args: Vec::new(),
            config: serde_json::Value::Null,
        };
        let message = validate("  ", &executable).unwrap_err();
        assert!(message.contains("must not be empty"), "{message}");
    }

    #[tokio::test]
    async fn read_limited_keeps_a_bounded_prefix_and_drains_the_rest() {
        let input = b"0123456789";
        let truncated = read_limited(&input[..], 4).await.unwrap();
        assert_eq!(truncated.bytes, b"0123");
        assert!(truncated.truncated);

        let exact = read_limited(&input[..], input.len()).await.unwrap();
        assert_eq!(exact.bytes, input);
        assert!(!exact.truncated);
    }

    #[tokio::test]
    async fn worker_receives_protocol_request_and_returns_next_run() {
        let job = script_job(
            "echo_worker",
            request_echo_script(),
            json!({"marker": "present"}),
        );

        let next_run = job.job_body().await.expect("worker should succeed");

        assert_eq!(next_run, Some(Duration::from_secs(42)));
    }

    #[tokio::test]
    async fn omitted_next_run_uses_the_scheduler_default() {
        let script = response_script(r#"{"protocol":1,"ok":true}"#);
        let job = test_job("default_worker", &script);

        let next_run = job.job_body().await.expect("worker should succeed");

        assert_eq!(next_run, None);
    }

    #[tokio::test]
    async fn structured_failure_is_returned_as_an_error() {
        let script = response_script(r#"{"protocol":1,"ok":false,"error":"boom"}"#);
        let job = test_job("failing_worker", &script);

        let error = job.job_body().await.expect_err("worker reported failure");

        assert!(error.to_string().contains("reported failure: boom"));
    }

    #[tokio::test]
    async fn nonzero_exit_includes_bounded_stderr() {
        let job = test_job("exiting_worker", failing_exit_script());

        let error = job.job_body().await.expect_err("worker exited nonzero");
        let message = error.to_string();

        assert!(message.contains("worker exploded"), "{message}");
        assert!(message.contains("exited with"), "{message}");
    }

    #[tokio::test]
    async fn invalid_stdout_and_unsupported_protocol_are_errors() {
        let invalid = test_job("invalid_json_worker", &response_script("not json"));
        let message = invalid.job_body().await.unwrap_err().to_string();
        assert!(message.contains("invalid JSON on stdout"), "{message}");

        let mismatch = test_job(
            "wrong_protocol_worker",
            &response_script(r#"{"protocol":2,"ok":true}"#),
        );
        let message = mismatch.job_body().await.unwrap_err().to_string();
        assert!(
            message.contains("unsupported protocol version 2"),
            "{message}"
        );
    }

    #[tokio::test]
    async fn oversized_next_run_is_rejected() {
        let payload = format!(
            r#"{{"protocol":1,"ok":true,"next_run_secs":{}}}"#,
            MAX_NEXT_RUN_SECS + 1
        );
        let job = test_job("too_far_worker", &response_script(&payload));

        let error = job.job_body().await.unwrap_err();

        assert!(error.to_string().contains("exceeding the"), "{error}");
    }

    #[tokio::test]
    async fn large_stderr_is_drained_without_blocking_a_successful_worker() {
        let job = test_job("noisy_worker", large_stderr_script());

        let result = tokio::time::timeout(Duration::from_secs(10), job.job_body())
            .await
            .expect("large stderr must not deadlock the worker");

        assert_eq!(result.expect("worker should succeed"), None);
    }

    #[tokio::test]
    async fn oversized_stdout_is_rejected_after_draining_the_pipe() {
        let job = test_job("chatty_worker", stdout_overflow_script());

        let error = tokio::time::timeout(Duration::from_secs(10), job.job_body())
            .await
            .expect("oversized stdout must not deadlock the worker")
            .unwrap_err();

        assert!(error.to_string().contains("stdout exceeded"), "{error}");
    }

    #[tokio::test]
    async fn oversized_request_is_rejected_before_spawning_the_worker() {
        let spec = PluginJobSpec {
            command: PathBuf::from("missing-worker"),
            args: Vec::new(),
            config: json!({"blob": "x".repeat(MAX_REQUEST_BYTES)}),
        };
        let job = PluginJob::new("huge_request_worker".to_owned(), spec);

        let error = job.job_body().await.unwrap_err();

        assert!(error.to_string().contains("exceeding the"), "{error}");
    }

    #[tokio::test]
    async fn dropping_a_timed_out_attempt_kills_the_worker() {
        let dir = tempdir().unwrap();
        let pid_file = dir.path().join("worker.pid");
        let job = test_job("sleeping_worker", &sleeping_worker_script(&pid_file));

        let result = tokio::time::timeout(Duration::from_secs(4), job.job_body()).await;
        assert!(result.is_err(), "sleeping worker should time out");

        let pid = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if let Ok(text) = tokio::fs::read_to_string(&pid_file).await
                    && let Ok(pid) = text.trim().parse::<u32>()
                {
                    return pid;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("worker should write its pid before sleeping");

        wait_for_process_exit(pid).await;
    }
}
