// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;

use headers::{ContentType, HeaderMapExt};
use serde_json::Value;
use servo::protocol_handler::{
    DoneChannel, FetchContext, HttpStatus, NetworkError, ProtocolHandler, Request, ResourceFetchTiming, Response, ResponseBody, request_body_bytes,
};

use super::{API_HOST, Caller, runtime};

pub struct ExtensionProtocol;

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

fn fail(request: &Request) -> Response {
    Response::network_error(NetworkError::ResourceLoadError(format!("{} was not found", request.current_url())))
}

pub fn proxy_fetch(url: &str, method: &str, headers: &[(String, String)], body: Vec<u8>) -> Option<(u16, String, Vec<u8>)> {
    let parsed = url::Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let agent = ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(std::time::Duration::from_secs(60))).build().new_agent();
    let mut builder = http::Request::builder().method(method).uri(url);
    let mut agent_set = false;
    for (name, value) in headers {
        let lower = name.to_ascii_lowercase();
        if matches!(lower.as_str(), "host" | "content-length" | "connection") {
            continue;
        }
        if lower == "user-agent" {
            agent_set = true;
        }
        builder = builder.header(name.as_str(), value.as_str());
    }
    if !agent_set {
        builder = builder.header("User-Agent", concat!("Mimir/", env!("CARGO_PKG_VERSION")));
    }
    let request = builder.body(body).ok()?;
    let mut response = agent.run(request).ok()?;
    let status = response.status().as_u16();
    let mime = response.headers().get("content-type").and_then(|value| value.to_str().ok()).unwrap_or("application/octet-stream").to_string();
    let bytes = response.body_mut().with_config().limit(128 * 1024 * 1024).read_to_vec().ok()?;
    Some((status, mime, bytes))
}

impl ProtocolHandler for ExtensionProtocol {
    fn load<'a>(&'a self, request: &'a mut Request, _done_chan: &mut DoneChannel, _context: &FetchContext) -> Pin<Box<dyn Future<Output = Response> + Send + 'a>> {
        let url = request.current_url();
        let Some(runtime) = runtime() else {
            return Box::pin(std::future::ready(fail(request)));
        };
        let place = url.host_str().unwrap_or_default().to_string();
        let path = url.path().to_string();
        let origin = match &request.origin {
            servo::protocol_handler::RequestOrigin::Origin(origin) => Some(origin.ascii_serialization().trim_end_matches(":0").to_string()).filter(|text| text != "null"),
            _ => None,
        };
        let caller = Caller {
            tab: request.target_webview_id.map(|id| format!("s{id:?}")),
            frame: request.pipeline_id.map(|id| format!("{id:?}")),
            origin: origin.clone(),
        };
        let query: HashMap<String, String> = url.as_url().query_pairs().map(|(key, value)| (key.into_owned(), value.into_owned())).collect();
        let api = path.starts_with("/__mimir/") && matches!(&path["/__mimir/".len()..], "call" | "poll" | "fetch");
        if !api {
            if place == API_HOST {
                return Box::pin(std::future::ready(fail(request)));
            }
            let own = format!("{}://{place}", super::SCHEME);
            if let Some(origin) = origin.as_deref().filter(|origin| *origin != own) {
                let allowed = runtime.ext_for_war(&place, &path);
                if !allowed {
                    let _ = origin;
                    return Box::pin(std::future::ready(fail(request)));
                }
            }
            let response = match runtime.file(&place, &path, &caller) {
                Some((bytes, mime)) => respond(request, 200, bytes, mime),
                None => fail(request),
            };
            return Box::pin(std::future::ready(response));
        }
        let method = request.method.as_str().to_string();
        let body = request_body_bytes(request);
        Box::pin(async move {
            match &path["/__mimir/".len()..] {
                "call" => {
                    let mut bytes = body.await;
                    if bytes.is_empty() {
                        bytes = query.get("d").map(|text| text.as_bytes().to_vec()).unwrap_or_default();
                    }
                    let Ok(message) = serde_json::from_slice::<Value>(&bytes) else {
                        return respond(request, 400, Vec::new(), "text/plain");
                    };
                    let ctx = message.get("ctx").and_then(Value::as_str).unwrap_or_default().to_string();
                    let name = message.get("m").and_then(Value::as_str).unwrap_or_default().to_string();
                    let args = message.get("a").cloned().unwrap_or(Value::Null);
                    let value = runtime.call(&place, &ctx, &name, args, caller).await;
                    respond(request, 200, value.to_string().into_bytes(), "application/json")
                },
                "poll" => {
                    let names: Vec<String> = query.get("ctx").map(|text| text.split(',').filter(|name| !name.is_empty()).map(str::to_string).collect()).unwrap_or_default();
                    let result = if place == API_HOST { runtime.poll_many(&names).await } else { runtime.poll(&place, names.first().map(String::as_str).unwrap_or_default()).await };
                    match result {
                        Some(events) => respond(request, 200, events.to_string().into_bytes(), "application/json"),
                        None => respond(request, 410, b"[]".to_vec(), "application/json"),
                    }
                },
                "fetch" => {
                    if place == API_HOST || !runtime.may_proxy(&place, query.get("u").map(String::as_str).unwrap_or_default()) {
                        return respond(request, 403, Vec::new(), "text/plain");
                    }
                    let target = query.get("u").cloned().unwrap_or_default();
                    let headers: Vec<(String, String)> = query
                        .get("h")
                        .and_then(|text| serde_json::from_str::<Vec<(String, String)>>(text).ok())
                        .unwrap_or_default();
                    let wanted = query.get("m").cloned().unwrap_or(method);
                    let bytes = body.await;
                    let result = tokio::task::spawn_blocking(move || proxy_fetch(&target, &wanted, &headers, bytes)).await.ok().flatten();
                    match result {
                        Some((status, mime, bytes)) => respond(request, status, bytes, &mime),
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
