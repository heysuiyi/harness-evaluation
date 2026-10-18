use crate::{AppError, AppState, Result, text};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

const MAX_BODY: usize = 2 * 1024 * 1024;
const METHODS: [&str; 6] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD"];

fn protected_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "authorization"
            | "proxy-authorization"
            | "cookie"
            | "set-cookie"
            | "x-api-key"
            | "api-key"
            | "x-auth-token"
    )
}

pub(crate) fn validate_node(node: &Value) -> Result<()> {
    if !METHODS.contains(&node["method"].as_str().unwrap_or("GET")) {
        return Err(AppError::bad(
            "invalid_http_method",
            "请求方法须为 GET、POST、PUT、PATCH、DELETE 或 HEAD",
        ));
    }
    let url = node["url"]
        .as_str()
        .filter(|v| !v.trim().is_empty() && v.len() <= 8192)
        .ok_or_else(|| AppError::bad("invalid_http_url", "请求地址须为 1–8192 字节"))?;
    // Resolve dynamic addresses only at execution; the final URL is checked again before sending.
    if !url.contains("{{") {
        checked_url(url)?;
    }
    for field in ["headers", "query"] {
        if let Some(values) = node.get(field).filter(|v| !v.is_null()) {
            let values = values
                .as_object()
                .filter(|v| v.len() <= 100)
                .ok_or_else(|| {
                    AppError::bad(
                        "invalid_http_fields",
                        "请求头和查询参数须为最多 100 项的对象",
                    )
                })?;
            for (name, value) in values {
                if name.is_empty()
                    || name.len() > 200
                    || value.as_str().is_none_or(|v| v.len() > 8192)
                {
                    return Err(AppError::bad(
                        "invalid_http_fields",
                        "请求头和查询参数名称或字符串值无效",
                    ));
                }
                if field == "headers" {
                    if protected_header(name) {
                        return Err(AppError::bad(
                            "literal_http_secret",
                            "鉴权头仅允许由 secret_env 引用后端环境变量",
                        ));
                    }
                    reqwest::header::HeaderName::from_bytes(name.as_bytes())
                        .map_err(|_| AppError::bad("invalid_http_header", "请求头名称无效"))?;
                }
            }
        }
    }
    if node.get("timeout_ms").is_some()
        && node["timeout_ms"]
            .as_u64()
            .is_none_or(|v| !(100..=120_000).contains(&v))
    {
        return Err(AppError::bad(
            "invalid_timeout",
            "timeout_ms 范围为 100–120000",
        ));
    }
    if node["max_attempts"].as_u64().unwrap_or(1) != 1 {
        return Err(AppError::bad(
            "http_retry_not_supported",
            "HTTP 节点仅允许一次尝试，避免重复外部操作",
        ));
    }
    if let Some(env) = node.get("secret_env").filter(|v| !v.is_null()) {
        if env.as_str().is_none_or(|v| {
            v.is_empty()
                || v.len() > 200
                || !v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        }) {
            return Err(AppError::bad(
                "invalid_secret_env",
                "secret_env 须为后端环境变量名称",
            ));
        }
    }
    if node
        .get("response_path")
        .is_some_and(|p| !p.is_null() && p.as_str().is_none_or(|s| !valid_path(s)))
    {
        return Err(AppError::bad(
            "invalid_response_path",
            "响应路径须为点分字段",
        ));
    }
    if node["body"].to_string().len() > MAX_BODY {
        return Err(AppError::bad(
            "http_request_too_large",
            "请求正文不能超过 2 MB",
        ));
    }
    template_references(node)?;
    Ok(())
}

fn checked_url(url: &str) -> Result<reqwest::Url> {
    if url.len() > 8192 {
        return Err(AppError::bad(
            "invalid_http_url",
            "渲染后的请求地址不能超过 8192 字节",
        ));
    }
    let url =
        reqwest::Url::parse(url).map_err(|_| AppError::bad("invalid_http_url", "请求地址无效"))?;
    if !["http", "https"].contains(&url.scheme())
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(AppError::bad(
            "invalid_http_url",
            "请求地址仅支持 HTTP/HTTPS，不能含用户名、密码或片段",
        ));
    }
    Ok(url)
}

fn valid_path(path: &str) -> bool {
    path.is_empty()
        || path.strip_prefix("$.").unwrap_or(path).split('.').all(|p| {
            !p.is_empty()
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        })
}

fn field<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    let path = path.strip_prefix("$.").unwrap_or(path);
    if path.is_empty() {
        return Some(root);
    }
    if !valid_path(path) {
        return None;
    }
    path.split('.').try_fold(root, |value, key| {
        if let Some(array) = value.as_array() {
            key.parse::<usize>().ok().and_then(|index| array.get(index))
        } else {
            value.get(key)
        }
    })
}

fn references(template: &str) -> Result<Vec<String>> {
    let mut refs = Vec::new();
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        let end = after
            .find("}}")
            .ok_or_else(|| AppError::bad("invalid_http_template", "请求模板变量未闭合"))?;
        let path = after[..end].trim();
        if !valid_path(path)
            || !(path == "input"
                || path.starts_with("input.")
                || path == "sample.input"
                || path.starts_with("sample.input.")
                || path.starts_with("nodes."))
        {
            return Err(AppError::bad(
                "invalid_http_template",
                "请求模板只能引用 input、sample.input 或 nodes.<节点>.output",
            ));
        }
        if path.starts_with("nodes.") && path.split('.').nth(2) != Some("output") {
            return Err(AppError::bad(
                "invalid_http_template",
                "节点模板须使用 nodes.<节点>.output",
            ));
        }
        refs.push(path.to_owned());
        rest = &after[end + 2..];
    }
    Ok(refs)
}

pub(crate) fn template_references(node: &Value) -> Result<Vec<String>> {
    fn collect(value: &Value, refs: &mut Vec<String>) -> Result<()> {
        match value {
            Value::String(s) => refs.extend(references(s)?),
            Value::Array(a) => {
                for value in a {
                    collect(value, refs)?;
                }
            }
            Value::Object(o) => {
                for value in o.values() {
                    collect(value, refs)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    let mut refs = Vec::new();
    for key in ["url", "headers", "query", "body"] {
        collect(&node[key], &mut refs)?;
    }
    Ok(refs)
}

fn take_budget(budget: &mut usize, length: usize) -> Result<()> {
    *budget = budget
        .checked_sub(length)
        .ok_or_else(|| AppError::bad("http_request_too_large", "请求模板展开后超过大小限制"))?;
    Ok(())
}

fn json_size<T: serde::Serialize + ?Sized>(value: &T, limit: usize) -> Result<usize> {
    struct Counter {
        remaining: usize,
    }
    impl std::io::Write for Counter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.remaining = self
                .remaining
                .checked_sub(bytes.len())
                .ok_or_else(|| std::io::Error::other("size limit"))?;
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut writer = Counter { remaining: limit };
    serde_json::to_writer(&mut writer, value)
        .map_err(|_| AppError::bad("http_request_too_large", "请求模板展开后超过大小限制"))?;
    Ok(limit - writer.remaining)
}

fn charge_json<T: serde::Serialize + ?Sized>(value: &T, budget: &mut usize) -> Result<()> {
    let size = json_size(value, *budget)?;
    take_budget(budget, size)
}

fn append_fragment(output: &mut String, fragment: &str, budget: &mut usize) -> Result<()> {
    let encoded_length: usize = fragment
        .bytes()
        .map(|byte| match byte {
            b'"' | b'\\' | b'\n' | b'\r' | b'\t' | 8 | 12 => 2,
            0..=31 => 6,
            _ => 1,
        })
        .sum();
    take_budget(budget, encoded_length)?;
    output.push_str(fragment);
    Ok(())
}

fn render(value: &Value, context: &Value) -> Result<Value> {
    render_with_limit(value, context, MAX_BODY)
}

fn render_with_limit(value: &Value, context: &Value, mut limit: usize) -> Result<Value> {
    render_value(value, context, &mut limit)
}

fn render_value(value: &Value, context: &Value, budget: &mut usize) -> Result<Value> {
    match value {
        Value::String(template) => {
            let refs = references(template)?;
            if refs.is_empty() {
                charge_json(value, budget)?;
                return Ok(value.clone());
            }
            let trimmed = template.trim();
            if refs.len() == 1
                && trimmed.starts_with("{{")
                && trimmed.ends_with("}}")
                && trimmed[2..trimmed.len() - 2].trim() == refs[0]
            {
                let replacement = field(context, &refs[0]).ok_or_else(|| {
                    AppError::bad(
                        "missing_http_variable",
                        format!("缺少请求模板变量 {}", refs[0]),
                    )
                })?;
                charge_json(replacement, budget)?;
                return Ok(replacement.clone());
            }
            take_budget(budget, 2)?; // JSON string quotes
            let mut output = String::new();
            let mut rest = template.as_str();
            while let Some(start) = rest.find("{{") {
                append_fragment(&mut output, &rest[..start], budget)?;
                let after = &rest[start + 2..];
                let end = after.find("}}").unwrap();
                let key = after[..end].trim();
                let item = field(context, key).ok_or_else(|| {
                    AppError::bad("missing_http_variable", format!("缺少请求模板变量 {key}"))
                })?;
                if let Some(fragment) = item.as_str() {
                    append_fragment(&mut output, fragment, budget)?;
                } else {
                    json_size(item, *budget)?;
                    append_fragment(&mut output, &item.to_string(), budget)?;
                }
                rest = &after[end + 2..];
            }
            append_fragment(&mut output, rest, budget)?;
            Ok(json!(output))
        }
        Value::Array(a) => {
            take_budget(budget, 2 + a.len().saturating_sub(1))?;
            a.iter()
                .map(|v| render_value(v, context, budget))
                .collect::<Result<Vec<_>>>()
                .map(Value::Array)
        }
        Value::Object(o) => {
            take_budget(budget, 2 + o.len().saturating_sub(1) + o.len())?;
            o.iter()
                .map(|(k, v)| {
                    charge_json(k, budget)?;
                    Ok((k.clone(), render_value(v, context, budget)?))
                })
                .collect::<Result<serde_json::Map<_, _>>>()
                .map(Value::Object)
        }
        _ => {
            charge_json(value, budget)?;
            Ok(value.clone())
        }
    }
}

pub(crate) fn context(
    input: Value,
    sample_input: &Value,
    outputs: &HashMap<String, Value>,
) -> Value {
    let nodes: serde_json::Map<String, Value> = outputs
        .iter()
        .map(|(id, output)| (id.clone(), json!({"output":output})))
        .collect();
    json!({"input":input,"sample":{"input":sample_input},"nodes":nodes})
}

pub(crate) fn ancestors(workflow: &Value, node_id: &str) -> HashSet<String> {
    let mut all = HashSet::new();
    let mut pending = vec![node_id.to_owned()];
    while let Some(id) = pending.pop() {
        for edge in workflow["edges"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|e| e[1] == id)
        {
            if let Some(source) = edge[0].as_str() {
                if all.insert(source.to_owned()) {
                    pending.push(source.to_owned());
                }
            }
        }
    }
    all
}

fn redact(value: &mut Value, secret: Option<&str>) {
    match value {
        Value::String(s) => {
            if let Some(secret) = secret.filter(|s| !s.is_empty()) {
                *s = s.replace(secret, "[REDACTED]");
            }
        }
        Value::Array(a) => {
            for v in a {
                redact(v, secret);
            }
        }
        Value::Object(o) => {
            let original = std::mem::take(o);
            for (key, mut v) in original {
                if protected_header(&key) {
                    v = json!("[REDACTED]");
                } else {
                    redact(&mut v, secret);
                }
                let key = if let Some(secret) = secret.filter(|s| !s.is_empty()) {
                    key.replace(secret, "[REDACTED]")
                } else {
                    key
                };
                o.insert(key, v);
            }
        }
        _ => {}
    }
}

impl AppState {
    pub(crate) async fn execute_http(
        &self,
        node: &Value,
        context: &Value,
        run_id: Option<&str>,
    ) -> (Value, Value, Option<String>, bool) {
        match self.send_http(node, context, run_id).await {
            Ok((output, raw, error)) => (output, raw, error, false),
            Err(error) => (
                Value::Null,
                json!({}),
                Some(format!("{}: {}", error.1, error.2)),
                false,
            ),
        }
    }

    async fn send_http(
        &self,
        node: &Value,
        context: &Value,
        run_id: Option<&str>,
    ) -> Result<(Value, Value, Option<String>)> {
        validate_node(node)?;
        let url_value = render_with_limit(&node["url"], context, 8194)?;
        let mut url = checked_url(
            url_value
                .as_str()
                .ok_or_else(|| AppError::bad("invalid_http_url", "渲染后的请求地址须为字符串"))?,
        )?;
        if let Some(query) = node["query"].as_object() {
            for (key, value) in query {
                let value = text(&render_with_limit(value, context, 8194)?);
                if value.len() > 8192 {
                    return Err(AppError::bad(
                        "invalid_http_fields",
                        "渲染后的查询参数不能超过 8192 字节",
                    ));
                }
                url.query_pairs_mut().append_pair(key, &value);
            }
        }
        if url.as_str().len() > 8192 {
            return Err(AppError::bad(
                "invalid_http_url",
                "含查询参数的请求地址不能超过 8192 字节",
            ));
        }
        let method =
            reqwest::Method::from_bytes(node["method"].as_str().unwrap_or("GET").as_bytes())
                .unwrap();
        let mut request = self
            .client
            .request(method, url)
            .timeout(Duration::from_millis(
                node["timeout_ms"].as_u64().unwrap_or(30_000),
            ));
        if let Some(headers) = node["headers"].as_object() {
            for (name, value) in headers {
                let value = text(&render_with_limit(value, context, 8194)?);
                if value.len() > 8192 {
                    return Err(AppError::bad(
                        "invalid_http_header",
                        "渲染后的请求头值不能超过 8192 字节",
                    ));
                }
                let value = reqwest::header::HeaderValue::from_str(&value)
                    .map_err(|_| AppError::bad("invalid_http_header", "渲染后的请求头值无效"))?;
                request = request.header(name, value);
            }
        }
        let secret = if let Some(name) = node["secret_env"].as_str() {
            Some(
                std::env::var(name)
                    .ok()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        AppError::bad("missing_secret", "请求所引用的后端环境变量未配置")
                    })?,
            )
        } else {
            None
        };
        if let Some(secret) = &secret {
            request = request.bearer_auth(secret);
        }
        let body = render(&node["body"], context)?;
        if let Some(body) = body.as_str() {
            if !node["headers"].as_object().is_some_and(|headers| {
                headers
                    .keys()
                    .any(|key| key.eq_ignore_ascii_case("content-type"))
            }) {
                request =
                    request.header(reqwest::header::CONTENT_TYPE, "text/plain; charset=utf-8");
            }
            request = request.body(body.to_owned());
        } else if !body.is_null() {
            request = request.json(&body);
        }
        // This check occurs after rendering and persistence, immediately before the external send.
        if let Some(run_id) = run_id {
            if self.cancelled(run_id).await? {
                return Err(AppError::conflict(
                    "owner_cancelled",
                    "运行已取消，未发送请求",
                ));
            }
        }
        let mut response = request.send().await.map_err(|e| {
            AppError::bad(
                if e.is_timeout() {
                    "http_timeout"
                } else {
                    "http_transport"
                },
                "HTTP 请求未确认完成；未自动重试",
            )
        })?;
        let status = response.status().as_u16();
        let mut headers = serde_json::Map::new();
        for (name, value) in response.headers() {
            headers.insert(
                name.as_str().to_owned(),
                json!(value.to_str().unwrap_or("")),
            );
        }
        if response
            .content_length()
            .is_some_and(|len| len > MAX_BODY as u64)
        {
            return Err(AppError::bad(
                "http_response_too_large",
                "HTTP 响应不能超过 2 MB",
            ));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| AppError::bad("http_body_read", "HTTP 响应读取失败；未自动重试"))?
        {
            if bytes.len() + chunk.len() > MAX_BODY {
                return Err(AppError::bad(
                    "http_response_too_large",
                    "HTTP 响应不能超过 2 MB",
                ));
            }
            bytes.extend_from_slice(&chunk);
        }
        let body: Value = serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| json!(String::from_utf8_lossy(&bytes)));
        let mut raw = json!({"status":status,"headers":headers,"body":body});
        redact(&mut raw, secret.as_deref());
        let output = if let Some(path) = node["response_path"].as_str().filter(|p| !p.is_empty()) {
            match field(&raw, path) {
                Some(value) => value.clone(),
                None => {
                    return Ok((
                        Value::Null,
                        raw,
                        Some("http_response_path: 响应路径不存在".into()),
                    ));
                }
            }
        } else {
            raw.clone()
        };
        let error = (!(200..300).contains(&status)).then(|| format!("http_status: {status}"));
        Ok((output, raw, error))
    }

    pub async fn test_http_request(&self, body: Value) -> Result<Value> {
        let node = &body["node"];
        if node["type"] != "http" {
            return Err(AppError::bad("invalid_http_node", "调试请求须为 HTTP 节点"));
        }
        validate_node(node)?;
        let outputs: HashMap<String, Value> = body["outputs"]
            .as_object()
            .map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default();
        let input = body.get("input").cloned().unwrap_or_else(|| json!({}));
        let sample_input = body
            .get("sample_input")
            .cloned()
            .unwrap_or_else(|| input.clone());
        let context = context(input, &sample_input, &outputs);
        let clock = Instant::now();
        let (output, response, error, _) = self.execute_http(node, &context, None).await;
        Ok(
            json!({"output":output,"response":response,"duration_ms":clock.elapsed().as_millis() as u64,"error":error}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_expansion_uses_one_budget_across_strings_arrays_and_objects() {
        let context = json!({"input":{"large":"x".repeat(1024 * 1024)}});
        for template in [
            json!("{{input.large}}{{input.large}}{{input.large}}"),
            json!(["{{input.large}}", "{{input.large}}", "{{input.large}}"]),
            json!({"first":"{{input.large}}","second":"{{input.large}}","third":"{{input.large}}"}),
        ] {
            let error = render(&template, &context).unwrap_err();
            assert_eq!(error.1, "http_request_too_large");
        }
        let typed = json!({"quoted\"key":["{{ input.value }}","before-{{input.number}}-after\n"]});
        let context = json!({"input":{"value":[true,"quote\"\u{0001}"],"number":7}});
        let expected = json!({"quoted\"key":[[true,"quote\"\u{0001}"],"before-7-after\n"]});
        let size = serde_json::to_vec(&expected).unwrap().len();
        assert_eq!(render_with_limit(&typed, &context, size).unwrap(), expected);
        assert!(render_with_limit(&typed, &context, size - 1).is_err());
    }

    #[test]
    fn unusual_node_ids_and_empty_types_do_not_bypass_template_validation() {
        assert!(
            crate::validation::workflow(
                &json!([{"id":".","type":"http","url":"http://127.0.0.1"}]),
                &json!([]),
                "."
            )
            .is_ok()
        );
        assert!(
            crate::validation::workflow(
                &json!([{"id":"a","type":"","url":"http://127.0.0.1"}]),
                &json!([]),
                "a"
            )
            .is_err()
        );
        assert!(references("{{nodes...output}}").is_err());
        assert!(!valid_path("."));
    }

    #[test]
    fn reflected_authentication_secrets_are_removed_from_headers_values_and_keys() {
        let mut response = json!({"headers":{"set-cookie":"session=private","x-echo":"Bearer token-value"},"body":{"token-value":"prefix token-value suffix","Authorization":"other-private","nested":["token-value"]}});
        redact(&mut response, Some("token-value"));
        let serialized = response.to_string();
        assert!(!serialized.contains("token-value"));
        assert!(!serialized.contains("other-private"));
        assert!(!serialized.contains("session=private"));
    }

    #[tokio::test]
    async fn cancellation_is_rechecked_immediately_before_the_external_send() {
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        let dir = tempfile::tempdir().unwrap();
        let state = AppState::open(dir.path()).await.unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let observed = calls.clone();
        let app = axum::Router::new().route(
            "/",
            axum::routing::get(move || {
                let observed = observed.clone();
                async move {
                    observed.fetch_add(1, Ordering::SeqCst);
                    "called"
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        sqlx::query("INSERT INTO runs(id,status,body,request_hash,cancel_requested,created_at) VALUES('cancelled','cancelling',?,'fixture',1,?)")
            .bind(json!({"id":"cancelled"}).to_string()).bind(crate::now()).execute(&state.db).await.unwrap();
        let (_, _, error, _) = state
            .execute_http(
                &json!({"id":"http","type":"http","url":url}),
                &json!({"input":{}}),
                Some("cancelled"),
            )
            .await;
        assert!(error.unwrap().starts_with("owner_cancelled"));
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        server.abort();
    }
}
