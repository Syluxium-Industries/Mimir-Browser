// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use cef::*;
use serde_json::Value;

use super::{API_HOST, Caller, SCHEME, runtime};

struct SendBox<T>(T);

unsafe impl<T> Send for SendBox<T> {}

pub const LOADER_KEY: &str = "mimir_ext_loader";

pub fn register_scheme(registrar: Option<&mut SchemeRegistrar>) {
    if let Some(registrar) = registrar {
        registrar.add_custom_scheme(Some(&SCHEME.into()), crate::ubo::cef::scheme_options());
    }
}

pub fn register_factory() {
    if runtime().is_none() {
        return;
    }
    let mut factory = FactoryBuilder::new();
    register_scheme_handler_factory(Some(&SCHEME.into()), Some(&"".into()), Some(&mut factory));
}

pub fn register_factory_on(context: &RequestContext) {
    if runtime().is_none() {
        return;
    }
    let mut factory = FactoryBuilder::new();
    context.register_scheme_handler_factory(Some(&SCHEME.into()), Some(&"".into()), Some(&mut factory));
}

pub const AUTOFILL_KEY: &str = "mimir_autofill";

pub fn add_autofill(info: &mut DictionaryValue) {
    if crate::instance::private() {
        return;
    }
    info.set_string(Some(&AUTOFILL_KEY.into()), Some(&crate::autofill::SCRIPT.into()));
}

pub fn add_loader(info: &mut DictionaryValue) {
    if !super::any_enabled() {
        return;
    }
    info.set_string(Some(&LOADER_KEY.into()), Some(&super::loader_script().as_str().into()));
}

#[derive(Default)]
struct Reply {
    status: i32,
    mime: String,
    body: Vec<u8>,
    offset: usize,
}

fn origin_of(referrer: &str) -> Option<String> {
    if referrer.is_empty() {
        return None;
    }
    if let Some(host) = super::host_of_url(referrer) {
        return Some(format!("{SCHEME}://{host}"));
    }
    url::Url::parse(referrer).ok().map(|url| url.origin().ascii_serialization()).filter(|text| text != "null")
}

wrap_scheme_handler_factory! {
    struct FactoryBuilder;

    impl SchemeHandlerFactory {
        fn create(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            _scheme_name: Option<&CefString>,
            request: Option<&mut Request>,
        ) -> Option<ResourceHandler> {
            let referrer = request.map(|request| CefString::from(&request.referrer_url()).to_string()).unwrap_or_default();
            let frame_origin = frame.as_ref().map(|frame| CefString::from(&frame.url()).to_string()).and_then(|url| crate::passwords::origin_of(&url));
            let caller = Caller {
                tab: browser.map(|browser| crate::ubo::cef::tab_key(browser)),
                frame: frame.map(|frame| CefString::from(&frame.identifier()).to_string()),
                origin: frame_origin.or_else(|| origin_of(&referrer)),
            };
            Some(HandlerBuilder::new(Arc::new(Mutex::new(Reply::default())), Arc::new(caller)))
        }
    }
}

fn post_body(request: &Request) -> Vec<u8> {
    let Some(data) = request.post_data() else {
        return Vec::new();
    };
    let mut elements = Vec::new();
    data.elements(Some(&mut elements));
    let mut out = Vec::new();
    for element in elements.into_iter().flatten() {
        let count = element.bytes_count();
        if count == 0 {
            continue;
        }
        let mut chunk = vec![0u8; count];
        let read = element.bytes(count, chunk.as_mut_ptr());
        chunk.truncate(read);
        out.extend_from_slice(&chunk);
    }
    out
}

wrap_resource_handler! {
    struct HandlerBuilder {
        reply: Arc<Mutex<Reply>>,
        caller: Arc<Caller>,
    }

    impl ResourceHandler {
        fn open(
            &self,
            request: Option<&mut Request>,
            handle_request: Option<&mut ::std::os::raw::c_int>,
            callback: Option<&mut Callback>,
        ) -> ::std::os::raw::c_int {
            let (Some(request), Some(handle_request), Some(runtime)) = (request, handle_request, runtime()) else {
                return 0;
            };
            if self.reply.lock().unwrap().status != 0 {
                *handle_request = 1;
                return 1;
            }
            let Ok(url) = url::Url::parse(&CefString::from(&request.url()).to_string()) else {
                return 0;
            };
            let place = url.host_str().unwrap_or_default().to_string();
            let path = url.path().to_string();
            let api = path.starts_with("/__mimir/") && matches!(&path["/__mimir/".len()..], "call" | "poll" | "fetch");
            if !api {
                if place == API_HOST {
                    return 0;
                }
                let own = format!("{SCHEME}://{place}");
                if self.caller.origin.as_deref().is_some_and(|origin| origin != own) && !runtime.ext_for_war(&place, &path) {
                    return 0;
                }
                let Some((body, mime)) = runtime.file(&place, &path, &self.caller) else {
                    return 0;
                };
                *self.reply.lock().unwrap() = Reply { status: 200, mime: mime.into(), body, offset: 0 };
                *handle_request = 1;
                return 1;
            }
            let query: HashMap<String, String> = url.query_pairs().map(|(key, value)| (key.into_owned(), value.into_owned())).collect();
            let mut body = post_body(request);
            let method = CefString::from(&request.method()).to_string();
            let caller = (*self.caller).clone();
            let reply = self.reply.clone();
            let Some(callback) = callback.map(|callback| SendBox(callback.clone())) else {
                return 0;
            };
            *handle_request = 0;
            super::spawn(async move {
                let (status, mime, bytes) = match &path["/__mimir/".len()..] {
                    "call" => {
                        if body.is_empty() {
                            body = query.get("d").map(|text| text.as_bytes().to_vec()).unwrap_or_default();
                        }
                        match serde_json::from_slice::<Value>(&body) {
                            Ok(message) => {
                                let ctx = message.get("ctx").and_then(Value::as_str).unwrap_or_default().to_string();
                                let name = message.get("m").and_then(Value::as_str).unwrap_or_default().to_string();
                                let args = message.get("a").cloned().unwrap_or(Value::Null);
                                let value = runtime.call(&place, &ctx, &name, args, caller).await;
                                (200, "application/json".to_string(), value.to_string().into_bytes())
                            },
                            Err(_) => (400, "text/plain".to_string(), Vec::new()),
                        }
                    },
                    "poll" => {
                        let names: Vec<String> = query.get("ctx").map(|text| text.split(',').filter(|name| !name.is_empty()).map(str::to_string).collect()).unwrap_or_default();
                        let result = if place == API_HOST { runtime.poll_many(&names).await } else { runtime.poll(&place, names.first().map(String::as_str).unwrap_or_default()).await };
                        match result {
                            Some(events) => (200, "application/json".to_string(), events.to_string().into_bytes()),
                            None => (410, "application/json".to_string(), b"[]".to_vec()),
                        }
                    },
                    _ => {
                        let target = query.get("u").cloned().unwrap_or_default();
                        if place == API_HOST || !runtime.may_proxy(&place, &target) {
                            (403, "text/plain".to_string(), Vec::new())
                        } else {
                            let headers: Vec<(String, String)> = query.get("h").and_then(|text| serde_json::from_str::<Vec<(String, String)>>(text).ok()).unwrap_or_default();
                            let wanted = query.get("m").cloned().unwrap_or(method);
                            match tokio::task::spawn_blocking(move || super::protocol::proxy_fetch(&target, &wanted, &headers, body)).await.ok().flatten() {
                                Some((status, mime, bytes)) => (status as i32, mime, bytes),
                                None => (502, "text/plain".to_string(), Vec::new()),
                            }
                        }
                    },
                };
                *reply.lock().unwrap() = Reply { status, mime, body: bytes, offset: 0 };
                let callback = callback;
                callback.0.cont();
            });
            1
        }

        fn response_headers(
            &self,
            response: Option<&mut Response>,
            response_length: Option<&mut i64>,
            _redirect_url: Option<&mut CefString>,
        ) {
            let reply = self.reply.lock().unwrap();
            if let Some(response) = response {
                response.set_status(if reply.status == 0 { 404 } else { reply.status });
                response.set_mime_type(Some(&reply.mime.split(';').next().unwrap_or_default().trim().into()));
                response.set_header_by_name(Some(&"Access-Control-Allow-Origin".into()), Some(&"*".into()), 1);
                response.set_header_by_name(Some(&"Cache-Control".into()), Some(&"no-store".into()), 1);
            }
            if let Some(length) = response_length {
                *length = reply.body.len() as i64;
            }
        }

        fn read(
            &self,
            data_out: *mut u8,
            bytes_to_read: ::std::os::raw::c_int,
            bytes_read: Option<&mut ::std::os::raw::c_int>,
            _callback: Option<&mut ResourceReadCallback>,
        ) -> ::std::os::raw::c_int {
            let mut reply = self.reply.lock().unwrap();
            let left = reply.body.len().saturating_sub(reply.offset);
            let count = left.min(bytes_to_read.max(0) as usize);
            if let Some(bytes_read) = bytes_read {
                *bytes_read = count as i32;
            }
            if count == 0 {
                return 0;
            }
            unsafe {
                std::ptr::copy_nonoverlapping(reply.body.as_ptr().add(reply.offset), data_out, count);
            }
            reply.offset += count;
            1
        }
    }
}

#[derive(Default)]
struct Takeover {
    status: i32,
    mime: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    offset: usize,
    finished: bool,
    callback: Option<SendBox<Callback>>,
    running: Option<SendBox<Urlrequest>>,
}

wrap_urlrequest_client! {
    struct TakeoverClient {
        state: Arc<Mutex<Takeover>>,
        tab: String,
        url: String,
        kind: &'static str,
        method: String,
    }

    impl UrlrequestClient {
        fn on_download_data(&self, _request: Option<&mut Urlrequest>, data: *const u8, data_length: usize) {
            if data.is_null() || data_length == 0 {
                return;
            }
            let chunk = unsafe { std::slice::from_raw_parts(data, data_length) };
            self.state.lock().unwrap().body.extend_from_slice(chunk);
        }

        fn on_request_complete(&self, request: Option<&mut Urlrequest>) {
            if std::env::var_os("MIMIR_EXT_LOG").is_some() {
                eprintln!("mimir extension takeover done {} status {:?}", self.url, request.as_ref().map(|request| (request.request_status(), request.request_error())));
            }
            let response = request.and_then(|request| request.response());
            let mut state = self.state.lock().unwrap();
            if let Some(response) = response {
                state.status = response.status();
                let mime = CefString::from(&response.mime_type()).to_string();
                let charset = CefString::from(&response.charset()).to_string();
                state.mime = if charset.is_empty() { mime } else { format!("{mime}; charset={charset}") };
                let mut map = CefStringMultimap::new();
                response.header_map(Some(&mut map));
                let mut pairs: Vec<(String, String)> = map.into_iter().flat_map(|(name, values)| values.into_iter().map(move |value| (name.clone(), value))).collect();
                super::chromium_response_headers(&self.tab, &self.url, self.kind, &self.method, state.status as u16, &mut pairs);
                state.headers = pairs;
            } else {
                state.status = 502;
            }
            state.finished = true;
            state.running = None;
            if let Some(callback) = state.callback.take() {
                drop(state);
                callback.0.cont();
            }
        }
    }
}

wrap_task! {
    struct StartTask {
        parts: Arc<Mutex<Option<(SendBox<Request>, SendBox<UrlrequestClient>, Option<SendBox<RequestContext>>)>>>,
        state: Arc<Mutex<Takeover>>,
    }

    impl Task {
        fn execute(&self) {
            let Some((mut request, mut client, context)) = self.parts.lock().unwrap().take() else {
                return;
            };
            let mut context = context.map(|context| context.0);
            match urlrequest_create(Some(&mut request.0), Some(&mut client.0), context.as_mut()) {
                Some(running) => {
                    let mut state = self.state.lock().unwrap();
                    if !state.finished {
                        state.running = Some(SendBox(running));
                    }
                },
                None => {
                    let mut state = self.state.lock().unwrap();
                    state.status = 502;
                    state.finished = true;
                    if let Some(callback) = state.callback.take() {
                        drop(state);
                        callback.0.cont();
                    }
                },
            }
        }
    }
}

wrap_resource_handler! {
    struct TakeoverHandler {
        state: Arc<Mutex<Takeover>>,
        tab: String,
        kind: &'static str,
        context: Arc<Mutex<Option<SendBox<RequestContext>>>>,
    }

    impl ResourceHandler {
        fn open(
            &self,
            request: Option<&mut Request>,
            handle_request: Option<&mut ::std::os::raw::c_int>,
            callback: Option<&mut Callback>,
        ) -> ::std::os::raw::c_int {
            let (Some(request), Some(handle_request), Some(callback)) = (request, handle_request, callback) else {
                return 0;
            };
            let Some(mut copy) = request_create() else {
                return 0;
            };
            let url = CefString::from(&request.url()).to_string();
            let method = CefString::from(&request.method()).to_string();
            copy.set_url(Some(&url.as_str().into()));
            copy.set_method(Some(&method.as_str().into()));
            let mut map = CefStringMultimap::new();
            request.header_map(Some(&mut map));
            let mut headers = CefStringMultimap::new();
            for (name, values) in map {
                for value in values {
                    headers.append(&name, &value);
                }
            }
            copy.set_header_map(Some(&mut headers));
            if let Some(mut data) = request.post_data() {
                copy.set_post_data(Some(&mut data));
            }
            let referrer = CefString::from(&request.referrer_url()).to_string();
            if !referrer.is_empty() {
                copy.set_referrer(Some(&referrer.as_str().into()), request.referrer_policy());
            }
            self.state.lock().unwrap().callback = Some(SendBox(callback.clone()));
            let client = TakeoverClient::new(self.state.clone(), self.tab.clone(), url, self.kind, method);
            let context = self.context.lock().unwrap().take();
            let mut task = StartTask::new(Arc::new(Mutex::new(Some((SendBox(copy), SendBox(client), context)))), self.state.clone());
            post_task(ThreadId::UI, Some(&mut task));
            *handle_request = 0;
            1
        }

        fn response_headers(
            &self,
            response: Option<&mut Response>,
            response_length: Option<&mut i64>,
            _redirect_url: Option<&mut CefString>,
        ) {
            let state = self.state.lock().unwrap();
            if let Some(response) = response {
                response.set_status(if state.status == 0 { 502 } else { state.status });
                let mime = state.mime.split(';').next().unwrap_or_default().trim().to_string();
                response.set_mime_type(Some(&mime.as_str().into()));
                if let Some(charset) = state.mime.split("charset=").nth(1) {
                    response.set_charset(Some(&charset.trim().into()));
                }
                let mut map = CefStringMultimap::new();
                for (name, value) in &state.headers {
                    if !name.eq_ignore_ascii_case("content-encoding") && !name.eq_ignore_ascii_case("content-length") && !name.eq_ignore_ascii_case("transfer-encoding") {
                        map.append(name, value);
                    }
                }
                response.set_header_map(Some(&mut map));
            }
            if let Some(length) = response_length {
                *length = state.body.len() as i64;
            }
        }

        fn read(
            &self,
            data_out: *mut u8,
            bytes_to_read: ::std::os::raw::c_int,
            bytes_read: Option<&mut ::std::os::raw::c_int>,
            _callback: Option<&mut ResourceReadCallback>,
        ) -> ::std::os::raw::c_int {
            let mut state = self.state.lock().unwrap();
            let left = state.body.len().saturating_sub(state.offset);
            let count = left.min(bytes_to_read.max(0) as usize);
            if let Some(bytes_read) = bytes_read {
                *bytes_read = count as i32;
            }
            if count == 0 {
                return 0;
            }
            unsafe {
                std::ptr::copy_nonoverlapping(state.body.as_ptr().add(state.offset), data_out, count);
            }
            state.offset += count;
            1
        }

        fn cancel(&self) {
            if let Some(running) = self.state.lock().unwrap().running.take() {
                running.0.cancel();
            }
        }
    }
}

pub fn takeover(browser: &Browser, request: &Request, tab: String) -> Option<ResourceHandler> {
    let url = CefString::from(&request.url()).to_string();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return None;
    }
    let kind = crate::ubo::cef::request_kind(request.resource_type());
    if !matches!(kind, "main_frame" | "sub_frame" | "xmlhttprequest" | "script" | "stylesheet" | "other") {
        return None;
    }
    let method = CefString::from(&request.method()).to_string();
    if !super::chromium_needs_response_rewrite(&tab, &url, kind, &method) {
        return None;
    }
    if std::env::var_os("MIMIR_EXT_LOG").is_some() {
        eprintln!("mimir extension takeover {url}");
    }
    let context = browser.host().and_then(|host| host.request_context()).map(SendBox);
    Some(TakeoverHandler::new(Arc::new(Mutex::new(Takeover::default())), tab, kind, Arc::new(Mutex::new(context))))
}
