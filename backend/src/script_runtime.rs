use crate::{AppError, Result};
use rhai::{Dynamic, Engine, Scope};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::io::AsyncWriteExt;

const MAX_INPUT: usize = 2 * 1024 * 1024;
const MAX_OUTPUT: usize = 1024 * 1024;

pub(crate) fn validate(node: &Value) -> Result<()> {
    if node["code"]
        .as_str()
        .is_none_or(|s| s.trim().is_empty() || s.len() > 50_000)
    {
        return Err(AppError::bad("invalid_script", "脚本正文须为 1–50000 字节"));
    }
    Ok(())
}

// Only this command-line worker evaluates user code. It never opens the database,
// starts the HTTP service or inherits the server environment.
pub fn run_worker() {
    let result = (|| -> std::result::Result<Value, String> {
        let mut input = Vec::new();
        std::io::stdin()
            .take((MAX_INPUT + 1) as u64)
            .read_to_end(&mut input)
            .map_err(|_| "script_input".to_owned())?;
        if input.len() > MAX_INPUT {
            return Err("script_input_too_large".into());
        }
        let request: Value =
            serde_json::from_slice(&input).map_err(|_| "script_input".to_owned())?;
        validate(&request).map_err(|e| e.1)?;
        let mut engine = Engine::new();
        engine
            .disable_symbol("import")
            .disable_symbol("export")
            .disable_symbol("eval");
        engine.set_max_operations(100_000);
        engine.set_max_call_levels(32);
        engine.set_max_expr_depths(32, 16);
        engine.set_max_variables(128);
        engine.set_max_functions(32);
        engine.set_max_modules(0);
        engine.set_max_string_size(MAX_OUTPUT);
        engine.set_max_array_size(10_000);
        engine.set_max_map_size(256);
        engine.on_print(|_| {});
        engine.on_debug(|_, _, _| {});
        let start = Instant::now();
        engine.on_progress(move |_| {
            (start.elapsed() > Duration::from_millis(1500)).then(|| Dynamic::from("script_timeout"))
        });
        let mut scope = Scope::new();
        let context = &request["context"];
        for key in ["input", "sample", "nodes"] {
            let dynamic =
                rhai::serde::to_dynamic(&context[key]).map_err(|_| "script_input".to_owned())?;
            scope.push_constant(key, dynamic);
        }
        let value = engine
            .eval_with_scope::<Dynamic>(&mut scope, request["code"].as_str().unwrap())
            .map_err(|error| {
                let message = error.to_string();
                let message: String = message.chars().take(400).collect();
                format!("script_execution: {message}")
            })?;
        let output: Value = rhai::serde::from_dynamic(&value)
            .map_err(|_| "script_output: 脚本须返回可序列化 JSON 的值".to_owned())?;
        if serde_json::to_vec(&output)
            .map_err(|_| "script_output".to_owned())?
            .len()
            > MAX_OUTPUT
        {
            return Err("script_output_too_large".into());
        }
        Ok(output)
    })();
    let response = match result {
        Ok(output) => json!({"output":output,"error":null}),
        Err(error) => json!({"output":null,"error":error}),
    };
    if let Ok(bytes) = serde_json::to_vec(&response) {
        let _ = std::io::stdout().write_all(&bytes);
    }
}

pub(crate) async fn execute(node: &Value, context: &Value) -> (Value, Value, Option<String>, bool) {
    let result = execute_process(node, context).await;
    match result {
        Ok(output) => (
            output.clone(),
            json!({"processor":"rhai","runtime":"isolated_process","output":output}),
            None,
            false,
        ),
        Err(error) => (
            Value::Null,
            json!({"processor":"rhai","runtime":"isolated_process"}),
            Some(format!("{}: {}", error.1, error.2)),
            false,
        ),
    }
}

async fn execute_process(node: &Value, context: &Value) -> Result<Value> {
    validate(node)?;
    let bytes = serde_json::to_vec(&json!({"code":node["code"],"context":context}))
        .map_err(|_| AppError::bad("script_input", "脚本输入无法序列化"))?;
    if bytes.len() > MAX_INPUT {
        return Err(AppError::bad(
            "script_input_too_large",
            "脚本输入不能超过 2 MB",
        ));
    }
    let current = std::env::current_exe()
        .map_err(|_| AppError::bad("script_worker_unavailable", "无法定位脚本执行器"))?;
    let executable = if current.parent().is_some_and(|p| p.ends_with("deps")) {
        current
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join(if cfg!(windows) {
                "harness-evaluation.exe"
            } else {
                "harness-evaluation"
            })
    } else {
        current
    };
    let dir = tempfile::tempdir()
        .map_err(|_| AppError::bad("script_worker_unavailable", "无法创建脚本临时目录"))?;
    let mut command = tokio::process::Command::new(executable);
    command
        .arg("--script-worker")
        .env_clear()
        .current_dir(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    let mut child = command
        .spawn()
        .map_err(|_| AppError::bad("script_worker_unavailable", "无法启动脚本独立执行器"))?;
    #[cfg(windows)]
    let _memory_job = limit_worker(&child)?;
    let mut stdin = child.stdin.take().unwrap();
    let output = tokio::time::timeout(Duration::from_secs(2), async move {
        stdin.write_all(&bytes).await?;
        drop(stdin);
        child.wait_with_output().await
    })
    .await
    .map_err(|_| AppError::bad("script_timeout", "脚本执行超过 2 秒，已终止进程"))?
    .map_err(|_| AppError::bad("script_process", "脚本进程通信失败"))?;
    if !output.status.success() {
        return Err(AppError::bad("script_process", "脚本进程异常结束"));
    }
    if output.stdout.len() > MAX_OUTPUT + 1024 {
        return Err(AppError::bad(
            "script_output_too_large",
            "脚本输出不能超过 1 MB",
        ));
    }
    let response: Value = serde_json::from_slice(&output.stdout)
        .map_err(|_| AppError::bad("script_output", "脚本输出无法解析"))?;
    if let Some(error) = response["error"].as_str() {
        return Err(AppError::bad("script_execution", error));
    }
    Ok(response["output"].clone())
}

#[cfg(windows)]
fn limit_worker(child: &tokio::process::Child) -> Result<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOB_OBJECT_LIMIT_PROCESS_MEMORY, JOB_OBJECT_LIMIT_PROCESS_TIME,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };
    unsafe {
        let raw = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if raw.is_null() {
            return Err(AppError::bad(
                "script_resource_limit",
                "无法创建脚本资源限制",
            ));
        }
        let job = std::os::windows::io::OwnedHandle::from_raw_handle(raw);
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_PROCESS_MEMORY
            | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            | JOB_OBJECT_LIMIT_PROCESS_TIME;
        limits.BasicLimitInformation.PerProcessUserTimeLimit = 20_000_000;
        limits.ProcessMemoryLimit = 128 * 1024 * 1024;
        let handle = child
            .raw_handle()
            .ok_or_else(|| AppError::bad("script_resource_limit", "脚本进程已结束"))?;
        if SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            &limits as *const _ as *const _,
            std::mem::size_of_val(&limits) as u32,
        ) == 0
            || AssignProcessToJobObject(job.as_raw_handle(), handle) == 0
        {
            return Err(AppError::bad(
                "script_resource_limit",
                "无法应用脚本内存和 CPU 限制",
            ));
        }
        Ok(job)
    }
}
