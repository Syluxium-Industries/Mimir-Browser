// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

(function(body) {
'use strict';
if (!/^https?:$/.test(location.protocol)) {
    return;
}
const H = 'mimir-ubo://host/';
const realWindow = window;
const XHR = realWindow.XMLHttpRequest;
const realFetch = realWindow.fetch.bind(realWindow);
const realStringify = JSON.stringify;
const realParse = JSON.parse;
let ctx = '';
function sync(m, a) {
    try {
        const x = new XHR();
        x.open('GET', H + 'call?d=' + encodeURIComponent(realStringify({ ctx, m, a })), false);
        x.send();
        return realParse(x.responseText);
    } catch (e) {
        return null;
    }
}
function post(m, a) {
    return realFetch(H + 'call?d=' + encodeURIComponent(realStringify({ ctx, m, a })))
        .then(r => r.json())
        .catch(() => null);
}
const hello = sync('hello', { url: location.href, top: realWindow === realWindow.top });
if (!hello || !hello.ok) {
    return;
}
ctx = hello.ctx;
class Ev {
    constructor() { this.l = []; }
    addListener(f) { if (!this.l.includes(f)) { this.l.push(f); } }
    removeListener(f) { this.l = this.l.filter(x => x !== f); }
    hasListener(f) { return this.l.includes(f); }
    fire(...a) { for (const f of this.l.slice()) { try { f(...a); } catch (e) { } } }
}
const store = Object.create(null);
const own = new Set(['vAPI', 'chrome', 'browser', 'vapiScripting', '__mimirMain']);
const env = new Proxy(store, {
    get(t, k) {
        if (k in t) { return t[k]; }
        const v = realWindow[k];
        if (typeof v === 'function' && typeof k === 'string' && /^[a-z]/.test(k)) {
            return v.bind(realWindow);
        }
        return v;
    },
    set(t, k, v) {
        if (own.has(k) || k in t) { t[k] = v; } else { realWindow[k] = v; }
        return true;
    },
    has(t, k) { return k in t || k in realWindow; },
    deleteProperty(t, k) { delete t[k]; return true; },
});
const onMessage = new Ev();
const port = () => ({ name: '', onMessage: new Ev(), onDisconnect: new Ev(), postMessage() {}, disconnect() {} });
const api = {
    runtime: {
        id: 'mimir',
        lastError: undefined,
        getURL: p => 'mimir-ubo://ext/' + String(p).replace(/^\//, ''),
        sendMessage(msg, cb) {
            post('msg', { msg }).then(r => {
                if (typeof cb === 'function') {
                    try { cb(r ? r.r : undefined); } catch (e) { }
                }
            });
        },
        onMessage,
        connect: port,
        onConnect: new Ev(),
    },
    i18n: { getMessage: () => '', getUILanguage: () => navigator.language },
    extension: { inIncognitoContext: false },
};
store.chrome = api;
const native = typeof realWindow.__mimirCompile === 'function' ? realWindow.__mimirCompile : null;
try { delete realWindow.__mimirCompile; } catch (e) { }
const runner = native ? null : Function('self', 'globalThis', 'chrome', 'browser', 'vAPI', '__c', 'return eval(__c)');
if (native) {
    store.__mimirMain = code => { try { native(String(code)); } catch (e) { } };
}
function run(code) {
    try {
        if (native) {
            const fn = native('(function(self, globalThis, chrome, browser, vAPI) {\n' + code + '\n})');
            return typeof fn === 'function' ? fn(env, env, store.chrome, store.browser || store.chrome, store.vAPI) : undefined;
        }
        return runner(env, env, store.chrome, store.browser || store.chrome, store.vAPI, code);
    } catch (e) {
        return undefined;
    }
}
const styles = new Map();
let pendingStyles = [];
function root() {
    return document.head || document.documentElement;
}
function placeStyles() {
    const parent = root();
    if (!parent) { return false; }
    for (const s of pendingStyles) { parent.appendChild(s); }
    pendingStyles = [];
    return true;
}
function addStyle(code) {
    if (styles.has(code)) { return; }
    const s = document.createElement('style');
    s.textContent = code;
    styles.set(code, s);
    pendingStyles.push(s);
    if (!placeStyles()) {
        const watcher = new MutationObserver(() => {
            if (placeStyles()) { watcher.disconnect(); }
        });
        watcher.observe(document, { childList: true, subtree: true });
    }
}
function removeStyle(code) {
    const s = styles.get(code);
    if (!s) { return; }
    styles.delete(code);
    s.remove();
    pendingStyles = pendingStyles.filter(x => x !== s);
}
function handle(e) {
    switch (e.t) {
    case 'exec': {
        const r = run(e.code);
        let out = null;
        try { out = realParse(realStringify(r === undefined ? null : r)); } catch (x) { }
        if (e.id) { post('execResult', { id: e.id, r: out }); }
        break;
    }
    case 'css':
        for (const c of e.add || []) { addStyle(c); }
        for (const c of e.remove || []) { removeStyle(c); }
        break;
    case 'msg':
        onMessage.fire(e.msg, { id: 'mimir' }, () => {});
        break;
    }
}
let live = true;
async function pump() {
    while (live) {
        let events = null;
        try {
            const r = await realFetch(H + 'poll?ctx=' + encodeURIComponent(ctx));
            if (r.status === 410) { return; }
            events = await r.json();
        } catch (e) {
            await new Promise(done => realWindow.setTimeout(done, 1000));
            continue;
        }
        for (const e of events || []) { handle(e); }
    }
}
realWindow.addEventListener('pagehide', () => { live = false; sync('bye', {}); }, true);
try {
    body(env, env, store.chrome, store.chrome);
} catch (e) {
}
for (const code of hello.code || []) { run(code); }
for (const c of hello.css || []) { addStyle(c); }
pump();
})
