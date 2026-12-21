// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::future::Future;
use std::pin::Pin;

use headers::{ContentType, HeaderMapExt};
use servo::protocol_handler::{
    DoneChannel, FetchContext, HttpStatus, NetworkError, ProtocolHandler, Request, ResourceFetchTiming, Response, ResponseBody, request_body_bytes,
};
use serde_json::Value;

use super::{Caller, host};

pub struct UboProtocol;

fn respond(request: &Request, status: u16, body: Vec<u8>, mime: &str) -> Response {
    let mut response = Response::new(request.current_url(), ResourceFetchTiming::new(request.timing_type()));
    *response.body.lock() = ResponseBody::Done(body);
    if let Ok(mime) = mime.parse::<mime::Mime>() {
        response.headers.typed_insert(ContentType::from(mime));
    }
    response.headers.insert("access-control-allow-origin", http::HeaderValue::from_static("*"));
    response.headers.insert("cache-control", http::HeaderValue::from_static("no-store"));
    response.status = HttpStatus::new_raw(status, Vec::new());
    response
}

fn json(request: &Request, value: &Value) -> Response {
    respond(request, 200, value.to_string().into_bytes(), "application/json")
}

fn fail(request: &Request) -> Response {
    Response::network_error(NetworkError::ResourceLoadError(format!("{} was not found", request.current_url())))
}

fn fetch_remote(url: &str) -> Option<(u16, Vec<u8>)> {
    let parsed = url::Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let agent = ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(std::time::Duration::from_secs(60))).build().new_agent();
    let mut response = agent.get(url).header("User-Agent", concat!("Mimir/", env!("CARGO_PKG_VERSION"))).call().ok()?;
    let status = response.status().as_u16();
    let body = response.body_mut().with_config().limit(64 * 1024 * 1024).read_to_vec().ok()?;
    Some((status, body))
}

impl ProtocolHandler for UboProtocol {
    fn load<'a>(&'a self, request: &'a mut Request, _done_chan: &mut DoneChannel, _context: &FetchContext) -> Pin<Box<dyn Future<Output = Response> + Send + 'a>> {
        let url = request.current_url();
        let Some(host) = host() else {
            return Box::pin(std::future::ready(fail(request)));
        };
        let place = url.host_str().unwrap_or_default().to_string();
        let path = url.path().to_string();
        if place == "ext" {
            let response = match host.file(&path) {
                Some((bytes, mime)) => respond(request, 200, bytes, mime),
                None => {
                    if std::env::var_os("MIMIR_BLOCKER_LOG").is_some() {
                        eprintln!("mimir blocker: missing file {path}");
                    }
                    fail(request)
                },
            };
            return Box::pin(std::future::ready(response));
        }
        if place != "host" {
            return Box::pin(std::future::ready(fail(request)));
        }
        let query: std::collections::HashMap<String, String> = url.as_url().query_pairs().map(|(key, value)| (key.into_owned(), value.into_owned())).collect();
        let caller = Caller {
            tab: request.target_webview_id.map(|id| format!("s{id:?}")),
            frame: request.pipeline_id.map(|id| format!("{id:?}")),
        };
        let body = request_body_bytes(request);
        Box::pin(async move {
            match path.as_str() {
                "/call" => {
                    let mut bytes = body.await;
                    if bytes.is_empty() {
                        bytes = query.get("d").map(|text| text.as_bytes().to_vec()).unwrap_or_default();
                    }
                    let Ok(message) = serde_json::from_slice::<Value>(&bytes) else {
                        return respond(request, 400, Vec::new(), "text/plain");
                    };
                    let ctx = message.get("ctx").and_then(Value::as_str).unwrap_or_default().to_string();
                    let method = message.get("m").and_then(Value::as_str).unwrap_or_default().to_string();
                    let args = message.get("a").cloned().unwrap_or(Value::Null);
                    let value = host.call(&ctx, &method, args, caller).await;
                    json(request, &value)
                },
                "/poll" => {
                    let ctx = query.get("ctx").cloned().unwrap_or_default();
                    match host.poll(&ctx).await {
                        Some(events) => json(request, &events),
                        None => respond(request, 410, b"[]".to_vec(), "application/json"),
                    }
                },
                "/fetch" => {
                    let target = query.get("u").cloned().unwrap_or_default();
                    let result = tokio::task::spawn_blocking(move || fetch_remote(&target)).await.ok().flatten();
                    match result {
                        Some((status, bytes)) => respond(request, status, bytes, "text/plain; charset=utf-8"),
                        None => fail(request),
                    }
                },
                _ => fail(request),
            }
        })
    }

    fn is_fetchable(&self) -> bool {
        true
    }

    fn is_secure(&self) -> bool {
        true
    }

    fn bypasses_csp(&self) -> bool {
        true
    }
}
