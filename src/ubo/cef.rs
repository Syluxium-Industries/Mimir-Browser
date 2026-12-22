// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use cef::*;
use serde_json::Value;

use super::{Caller, Decision, RequestInfo, host};

const SCRIPT_KEY: &str = "mimir_ubo_content";

struct SendBox<T>(T);

unsafe impl<T> Send for SendBox<T> {}

pub fn scheme_options() -> i32 {
    let flags = [SchemeOptions::STANDARD, SchemeOptions::SECURE, SchemeOptions::CORS_ENABLED, SchemeOptions::FETCH_ENABLED, SchemeOptions::CSP_BYPASSING];
    flags.iter().map(|flag| sys::cef_scheme_options_t::from(flag.clone()) as i32).fold(0, |all, flag| all | flag)
}

pub fn register_scheme(registrar: Option<&mut SchemeRegistrar>) {
    if let Some(registrar) = registrar {
        registrar.add_custom_scheme(Some(&super::SCHEME.into()), scheme_options());
    }
}

pub fn register_factory() {
    if host().is_none() {
        return;
    }
    let mut factory = FactoryBuilder::new();
    register_scheme_handler_factory(Some(&super::SCHEME.into()), Some(&"".into()), Some(&mut factory));
}

pub fn register_factory_on(context: &RequestContext) {
    if host().is_none() {
        return;
    }
    let mut factory = FactoryBuilder::new();
    context.register_scheme_handler_factory(Some(&super::SCHEME.into()), Some(&"".into()), Some(&mut factory));
}

pub fn extra_info() -> Option<DictionaryValue> {
    let mut info = dictionary_value_create()?;
    if let Some(script) = super::content_script() {
        info.set_string(Some(&SCRIPT_KEY.into()), Some(&script.as_str().into()));
    }
    crate::extensions::cef::add_loader(&mut info);
    crate::extensions::cef::add_autofill(&mut info);
    (info.size() > 0).then_some(info)
}

pub fn tab_key(browser: &Browser) -> String {
    format!("c{}", browser.identifier())
}

#[derive(Default)]
struct Reply {
    status: i32,
    mime: String,
    body: Vec<u8>,
    offset: usize,
}

wrap_scheme_handler_factory! {
    struct FactoryBuilder;

    impl SchemeHandlerFactory {
        fn create(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            _scheme_name: Option<&CefString>,
            _request: Option<&mut Request>,
        ) -> Option<ResourceHandler> {
            let caller = Caller {
                tab: browser.map(|browser| tab_key(browser)),
                frame: frame.map(|frame| CefString::from(&frame.identifier()).to_string()),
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
            let (Some(request), Some(handle_request), Some(host)) = (request, handle_request, host()) else {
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
            if place == "ext" {
                let Some((body, mime)) = host.file(url.path()) else {
                    return 0;
                };
                *self.reply.lock().unwrap() = Reply { status: 200, mime: mime.into(), body, offset: 0 };
                *handle_request = 1;
                return 1;
            }
            if place != "host" {
                return 0;
            }
            let query: HashMap<String, String> = url.query_pairs().map(|(key, value)| (key.into_owned(), value.into_owned())).collect();
            let path = url.path().to_string();
            let mut body = post_body(request);
            if body.is_empty() {
                body = query.get("d").map(|text| text.as_bytes().to_vec()).unwrap_or_default();
            }
            let caller = (*self.caller).clone();
            let reply = self.reply.clone();
            let Some(callback) = callback.map(|callback| SendBox(callback.clone())) else {
                return 0;
            };
            *handle_request = 0;
            super::spawn(async move {
                let (status, mime, bytes) = match path.as_str() {
                    "/call" => match serde_json::from_slice::<Value>(&body) {
                        Ok(message) => {
                            let ctx = message.get("ctx").and_then(Value::as_str).unwrap_or_default().to_string();
                            let method = message.get("m").and_then(Value::as_str).unwrap_or_default().to_string();
                            let args = message.get("a").cloned().unwrap_or(Value::Null);
                            let value = host.call(&ctx, &method, args, caller).await;
                            (200, "application/json", value.to_string().into_bytes())
                        },
                        Err(_) => (400, "text/plain", Vec::new()),
                    },
                    "/poll" => {
                        let ctx = query.get("ctx").cloned().unwrap_or_default();
                        match host.poll(&ctx).await {
                            Some(events) => (200, "application/json", events.to_string().into_bytes()),
                            None => (410, "application/json", b"[]".to_vec()),
                        }
                    },
                    _ => (404, "text/plain", Vec::new()),
                };
                *reply.lock().unwrap() = Reply { status, mime: mime.into(), body: bytes, offset: 0 };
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
                response.set_mime_type(Some(&reply.mime.as_str().into()));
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

pub fn request_kind(kind: ResourceType) -> &'static str {
    match kind {
        ResourceType::MAIN_FRAME => "main_frame",
        ResourceType::SUB_FRAME => "sub_frame",
        ResourceType::STYLESHEET => "stylesheet",
        ResourceType::SCRIPT | ResourceType::WORKER | ResourceType::SHARED_WORKER | ResourceType::SERVICE_WORKER => "script",
        ResourceType::IMAGE | ResourceType::FAVICON => "image",
        ResourceType::FONT_RESOURCE => "font",
        ResourceType::OBJECT | ResourceType::PLUGIN_RESOURCE => "object",
        ResourceType::MEDIA => "media",
        ResourceType::XHR => "xmlhttprequest",
        ResourceType::PING => "ping",
        ResourceType::CSP_REPORT => "csp_report",
        _ => "other",
    }
}

fn before_resource_load(served: &Arc<Mutex<Option<Reply>>>, browser: Option<&mut Browser>, frame: Option<&mut Frame>, request: Option<&mut Request>, callback: Option<&mut Callback>) -> ReturnValue {
    let (Some(browser), Some(request), Some(callback)) = (browser, request, callback) else {
        return ReturnValue::CONTINUE;
    };
    let url = CefString::from(&request.url()).to_string();
    if url.starts_with(super::EXT) || url.starts_with("mimir-ubo:") || !(url.starts_with("http") || url.starts_with("ws")) {
        return ReturnValue::CONTINUE;
    }
    let kind = request_kind(request.resource_type());
    let referrer = CefString::from(&request.referrer_url()).to_string();
    let initiator = if !referrer.is_empty() { Some(referrer) } else { frame.map(|frame| CefString::from(&frame.url()).to_string()).filter(|url| !url.is_empty()) };
    if crate::extensions::blocking_active() {
        let mut map = CefStringMultimap::new();
        request.header_map(Some(&mut map));
        let mut pairs: Vec<(String, String)> = map.into_iter().flat_map(|(name, values)| values.into_iter().map(move |value| (name.clone(), value))).collect();
        let method = CefString::from(&request.method()).to_string();
        if crate::extensions::chromium_request_headers(&tab_key(browser), &url, kind, &method, initiator.as_deref(), &mut pairs) {
            let mut updated = CefStringMultimap::new();
            for (name, value) in &pairs {
                updated.append(name, value);
            }
            request.set_header_map(Some(&mut updated));
        }
    }
    let info = RequestInfo {
        tab: tab_key(browser),
        url,
        method: CefString::from(&request.method()).to_string(),
        kind,
        main_frame: kind == "main_frame",
        initiator,
    };
    let held = SendBox((request.clone(), callback.clone()));
    let served = served.clone();
    let decide: Box<dyn FnOnce(Decision) + Send> = Box::new(move |decision| {
        let held = held;
        let (request, callback) = held.0;
        if let Some(target) = decision.redirect.filter(|target| !target.is_empty()) {
            if let Some((body, mime)) = super::redirect_body(&target) {
                *served.lock().unwrap() = Some(Reply { status: 200, mime: mime.into(), body, offset: 0 });
                callback.cont();
            } else {
                let mut task = RedirectTask::new(request, callback, target);
                post_task(ThreadId::IO, Some(&mut task));
            }
        } else if decision.cancel {
            callback.cancel();
        } else {
            callback.cont();
        }
    });
    match super::check_request(info, decide) {
        Some(_) => ReturnValue::CONTINUE,
        None => ReturnValue::CONTINUE_ASYNC,
    }
}

wrap_resource_request_handler! {
    struct RequestHandlerBuilder {
        served: Arc<Mutex<Option<Reply>>>,
    }

    impl ResourceRequestHandler {
        fn on_before_resource_load(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            callback: Option<&mut Callback>,
        ) -> ReturnValue {
            before_resource_load(&self.served, browser, frame, request, callback)
        }

        fn resource_handler(
            &self,
            browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
        ) -> Option<ResourceHandler> {
            if let Some(reply) = self.served.lock().unwrap().take() {
                return Some(HandlerBuilder::new(Arc::new(Mutex::new(reply)), Arc::new(Caller::default())));
            }
            let (browser, request) = (browser?, request?);
            crate::extensions::cef::takeover(browser, request, tab_key(browser))
        }
    }
}

pub fn request_handler() -> ResourceRequestHandler {
    RequestHandlerBuilder::new(Arc::new(Mutex::new(None)))
}

wrap_task! {
    struct RedirectTask {
        request: Request,
        callback: Callback,
        target: String,
    }

    impl Task {
        fn execute(&self) {
            self.request.set_url(Some(&self.target.as_str().into()));
            self.callback.cont();
        }
    }
}

static SCRIPTS: Mutex<Option<HashMap<i32, String>>> = Mutex::new(None);
static LOADERS: Mutex<Option<HashMap<i32, String>>> = Mutex::new(None);
static AUTOFILLS: Mutex<Option<HashMap<i32, String>>> = Mutex::new(None);

wrap_v8_handler! {
    struct CompileBuilder;

    impl V8Handler {
        fn execute(
            &self,
            _name: Option<&CefString>,
            _object: Option<&mut V8Value>,
            arguments: Option<&[Option<V8Value>]>,
            retval: Option<&mut Option<V8Value>>,
            _exception: Option<&mut CefString>,
        ) -> ::std::os::raw::c_int {
            let Some(code) = arguments.and_then(|list| list.first().cloned().flatten()).filter(|value| value.is_string() != 0) else {
                return 0;
            };
            let code = CefString::from(&code.string_value()).to_string();
            let Some(context) = v8_context_get_current_context() else {
                return 0;
            };
            let mut result = None;
            let mut error = None;
            context.eval(Some(&code.as_str().into()), Some(&"mimir-ubo:exec".into()), 1, Some(&mut result), Some(&mut error));
            if let Some(retval) = retval {
                *retval = result;
            }
            1
        }
    }
}

wrap_render_process_handler! {
    pub struct RenderBuilder;

    impl RenderProcessHandler {
        fn on_browser_created(&self, browser: Option<&mut Browser>, extra_info: Option<&mut DictionaryValue>) {
            let (Some(browser), Some(info)) = (browser, extra_info) else {
                return;
            };
            let loader_key = crate::extensions::cef::LOADER_KEY;
            if info.has_key(Some(&loader_key.into())) != 0 {
                let loader = CefString::from(&info.string(Some(&loader_key.into()))).to_string();
                LOADERS.lock().unwrap().get_or_insert_with(HashMap::new).insert(browser.identifier(), loader);
            }
            let autofill_key = crate::extensions::cef::AUTOFILL_KEY;
            if info.has_key(Some(&autofill_key.into())) != 0 {
                let script = CefString::from(&info.string(Some(&autofill_key.into()))).to_string();
                AUTOFILLS.lock().unwrap().get_or_insert_with(HashMap::new).insert(browser.identifier(), script);
            }
            if info.has_key(Some(&SCRIPT_KEY.into())) == 0 {
                return;
            }
            let script = CefString::from(&info.string(Some(&SCRIPT_KEY.into()))).to_string();
            SCRIPTS.lock().unwrap().get_or_insert_with(HashMap::new).insert(browser.identifier(), script);
        }

        fn on_browser_destroyed(&self, browser: Option<&mut Browser>) {
            let Some(browser) = browser else {
                return;
            };
            if let Some(map) = SCRIPTS.lock().unwrap().as_mut() {
                map.remove(&browser.identifier());
            }
            if let Some(map) = LOADERS.lock().unwrap().as_mut() {
                map.remove(&browser.identifier());
            }
            if let Some(map) = AUTOFILLS.lock().unwrap().as_mut() {
                map.remove(&browser.identifier());
            }
        }

        fn on_context_created(&self, browser: Option<&mut Browser>, frame: Option<&mut Frame>, context: Option<&mut V8Context>) {
            let (Some(browser), Some(frame), Some(context)) = (browser, frame, context) else {
                return;
            };
            let url = CefString::from(&frame.url()).to_string();
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                return;
            }
            let script = SCRIPTS.lock().unwrap().as_ref().and_then(|map| map.get(&browser.identifier()).cloned());
            let loader = LOADERS.lock().unwrap().as_ref().and_then(|map| map.get(&browser.identifier()).cloned());
            let autofill = AUTOFILLS.lock().unwrap().as_ref().and_then(|map| map.get(&browser.identifier()).cloned());
            if let Some(autofill) = autofill {
                let mut result = None;
                let mut error = None;
                context.eval(Some(&autofill.as_str().into()), Some(&"mimir:autofill".into()), 1, Some(&mut result), Some(&mut error));
            }
            if script.is_none() && loader.is_none() {
                return;
            }
            let Some(global) = context.global() else {
                return;
            };
            let install = |global: &V8Value| {
                let mut handler = CompileBuilder::new();
                let mut function = v8_value_create_function(Some(&"__mimirCompile".into()), Some(&mut handler));
                global.set_value_bykey(Some(&"__mimirCompile".into()), function.as_mut(), V8Propertyattribute::default());
            };
            if let Some(loader) = loader {
                install(&global);
                let mut result = None;
                let mut error = None;
                context.eval(Some(&loader.as_str().into()), Some(&"mimir-ubo:extensions".into()), 1, Some(&mut result), Some(&mut error));
            }
            if let Some(script) = script {
                install(&global);
                let mut result = None;
                let mut error = None;
                context.eval(Some(&script.as_str().into()), Some(&"mimir-ubo:content".into()), 1, Some(&mut result), Some(&mut error));
            }
            global.delete_value_bykey(Some(&"__mimirCompile".into()));
        }
    }
}

pub fn render_handler() -> RenderProcessHandler {
    RenderBuilder::new()
}
