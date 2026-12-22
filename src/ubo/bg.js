// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

(function() {
'use strict';
const H = 'mimir-ubo://host/';
try {
    if (typeof self.requestIdleCallback !== 'function') {
        var idleHandles = new Map();
        var idleNext = 1;
        self.requestIdleCallback = function (callback, options) {
            var handle = idleNext++;
            var start = Date.now();
            var timer = setTimeout(function () {
                idleHandles.delete(handle);
                callback({ didTimeout: false, timeRemaining: function () { return Math.max(0, 50 - (Date.now() - start)); } });
            }, 1);
            idleHandles.set(handle, timer);
            return handle;
        };
        self.cancelIdleCallback = function (handle) {
            clearTimeout(idleHandles.get(handle));
            idleHandles.delete(handle);
        };
    }
} catch (error) {
}

try {
    if (typeof HTMLDocument === 'function' && document instanceof HTMLDocument === false) {
        var baseInstance = Function.prototype[Symbol.hasInstance];
        Object.defineProperty(HTMLDocument, Symbol.hasInstance, {
            value: function (o) { return baseInstance.call(HTMLDocument, o) || (o instanceof Document && o.contentType === 'text/html'); },
            configurable: true,
        });
    }
} catch (error) {
}

const EXT = 'mimir-ubo://ext/';
const CTX = 'bg';
const XHR = self.XMLHttpRequest;
const realFetch = self.fetch.bind(self);
function sync(m, a) {
    try {
        const x = new XHR();
        x.open('POST', H + 'call', false);
        x.send(JSON.stringify({ ctx: CTX, m, a }));
        return JSON.parse(x.responseText);
    } catch (e) {
        return null;
    }
}
function post(m, a) {
    return realFetch(H + 'call', { method: 'POST', body: JSON.stringify({ ctx: CTX, m, a }) })
        .then(r => r.json())
        .catch(() => null);
}
function load(path) {
    try {
        const x = new XHR();
        x.open('GET', EXT + path, false);
        x.send();
        return x.status === 200 ? x.responseText : null;
    } catch (e) {
        return null;
    }
}
function proxied(url) {
    try {
        const u = new URL(url, location.href);
        if (u.protocol === 'http:' || u.protocol === 'https:') {
            return H + 'fetch?u=' + encodeURIComponent(u.href);
        }
    } catch (e) {
    }
    return url;
}
const open = XHR.prototype.open;
XHR.prototype.open = function(method, url, ...rest) {
    return open.call(this, method, proxied(url), ...rest);
};
self.fetch = function(input, init) {
    if (typeof input === 'string' || input instanceof URL) {
        return realFetch(proxied(String(input)), init);
    }
    return realFetch(input, init);
};
class Ev {
    constructor() { this.l = []; }
    addListener(f) { if (typeof f === 'function' && !this.l.includes(f)) { this.l.push(f); } }
    removeListener(f) { this.l = this.l.filter(x => x !== f); }
    hasListener(f) { return this.l.includes(f); }
    hasListeners() { return this.l.length !== 0; }
    fire(...a) {
        let out;
        for (const f of this.l.slice()) {
            try {
                const v = f(...a);
                if (v !== undefined) { out = v; }
            } catch (e) {
                console.error(e);
            }
        }
        return out;
    }
}
const runtime = { lastError: undefined };
function done(cb, value, error) {
    if (typeof cb !== 'function') { return; }
    runtime.lastError = error ? { message: error } : undefined;
    try { cb(value); } catch (e) { console.error(e); }
    runtime.lastError = undefined;
}
function callback(args) {
    return typeof args[args.length - 1] === 'function' ? args.pop() : undefined;
}
function remote(m) {
    return function(...args) {
        const cb = callback(args);
        post(m, args).then(r => done(cb, r ? r.r : undefined, r && r.e));
    };
}
function local(fn) {
    return function(...args) {
        const cb = callback(args);
        Promise.resolve().then(() => fn(...args)).then(v => done(cb, v), e => done(cb, undefined, String(e)));
    };
}
const manifest = JSON.parse(load('manifest.json') || '{}');
manifest.version = manifest.version || '0';
const messages = (() => {
    const out = {};
    const langs = [];
    const lang = (navigator.language || 'en').replace('-', '_');
    langs.push('en', lang.split('_')[0], lang);
    for (const l of langs) {
        const text = load('_locales/' + l + '/messages.json');
        if (!text) { continue; }
        try { Object.assign(out, JSON.parse(text)); } catch (e) { }
    }
    return out;
})();
function getMessage(key, subs) {
    const entry = messages[key];
    if (!entry) { return ''; }
    let text = entry.message || '';
    const list = subs === undefined ? [] : Array.isArray(subs) ? subs : [subs];
    text = text.replace(/\$(\d+)/g, (m, n) => list[n - 1] !== undefined ? String(list[n - 1]) : '');
    if (entry.placeholders) {
        text = text.replace(/\$([a-zA-Z0-9_]+)\$/g, (m, name) => {
            const p = entry.placeholders[name.toLowerCase()];
            if (!p) { return m; }
            return p.content.replace(/\$(\d+)/g, (x, n) => list[n - 1] !== undefined ? String(list[n - 1]) : '');
        });
    }
    return text.replace(/\$\$/g, '$');
}
const alarms = new Map();
const onAlarm = new Ev();
function createAlarm(name, info) {
    if (typeof name === 'object') { info = name; name = ''; }
    name = name || '';
    clearAlarm(name);
    const now = Date.now();
    const when = info.when || now + (info.delayInMinutes || info.periodInMinutes || 0) * 60000;
    const alarm = { name, scheduledTime: when, periodInMinutes: info.periodInMinutes };
    const fire = () => {
        onAlarm.fire({ name, scheduledTime: alarm.scheduledTime, periodInMinutes: alarm.periodInMinutes });
        if (alarm.periodInMinutes) {
            alarm.scheduledTime = Date.now() + alarm.periodInMinutes * 60000;
            alarm.timer = setTimeout(fire, alarm.periodInMinutes * 60000);
        } else {
            alarms.delete(name);
        }
    };
    alarm.timer = setTimeout(fire, Math.max(0, when - now));
    alarms.set(name, alarm);
}
function clearAlarm(name) {
    const alarm = alarms.get(name || '');
    if (!alarm) { return false; }
    clearTimeout(alarm.timer);
    alarms.delete(name || '');
    return true;
}
function setting() {
    return { get: local(() => ({ value: false, levelOfControl: 'not_controllable' })), set: local(() => undefined), clear: local(() => undefined), onChange: new Ev() };
}
const ResourceType = {};
for (const t of ['main_frame', 'sub_frame', 'stylesheet', 'script', 'image', 'font', 'object', 'xmlhttprequest', 'ping', 'csp_report', 'media', 'websocket', 'webtransport', 'webbundle', 'other']) {
    ResourceType[t.toUpperCase()] = t;
}
function wrEvent(name) {
    const ev = new Ev();
    const add = ev.addListener.bind(ev);
    let told = false;
    ev.addListener = (f) => {
        add(f);
        if (name === 'onBeforeRequest' && !told) {
            told = true;
            post('filtering', {});
        }
    };
    return ev;
}
const webRequest = {
    ResourceType,
    MAX_HANDLER_BEHAVIOR_CHANGED_CALLS_PER_10_MINUTES: 20,
    handlerBehaviorChanged: local(() => undefined),
    onBeforeRequest: wrEvent('onBeforeRequest'),
    onBeforeSendHeaders: wrEvent(),
    onSendHeaders: wrEvent(),
    onHeadersReceived: wrEvent(),
    onBeforeRedirect: wrEvent(),
    onResponseStarted: wrEvent(),
    onCompleted: wrEvent(),
    onErrorOccurred: wrEvent(),
};
const tabsEvents = { onCreated: new Ev(), onUpdated: new Ev(), onRemoved: new Ev(), onActivated: new Ev(), onReplaced: new Ev() };
const navEvents = { onBeforeNavigate: new Ev(), onCommitted: new Ev(), onDOMContentLoaded: new Ev(), onCompleted: new Ev(), onCreatedNavigationTarget: new Ev() };
const onMessage = new Ev();
const onConnect = new Ev();
let collecting = null;
const chrome = {
    runtime: Object.assign(runtime, {
        id: 'mimir',
        getURL: p => EXT + String(p).replace(/^\//, ''),
        getManifest: () => manifest,
        reload: () => location.reload(),
        onMessage,
        onConnect,
        onInstalled: new Ev(),
        onStartup: new Ev(),
        onUpdateAvailable: new Ev(),
        sendMessage: local(() => undefined),
        connect: () => ({ name: '', onMessage: new Ev(), onDisconnect: new Ev(), postMessage() {}, disconnect() {} }),
        getPlatformInfo: local(() => ({ os: 'linux', arch: 'x86-64' })),
        setUninstallURL: local(() => undefined),
    }),
    storage: {
        local: {
            get: remote('storage.get'),
            set: remote('storage.set'),
            remove: remote('storage.remove'),
            clear: remote('storage.clear'),
            getBytesInUse: remote('storage.bytes'),
            QUOTA_BYTES: 1073741824,
        },
        onChanged: new Ev(),
    },
    tabs: Object.assign({
        TAB_ID_NONE: -1,
        query: remote('tabs.query'),
        get: remote('tabs.get'),
        create: remote('tabs.create'),
        update: remote('tabs.update'),
        remove: remote('tabs.remove'),
        reload: remote('tabs.reload'),
        move: remote('tabs.move'),
        insertCSS: function(tabId, details, cb) { css(tabId, details, 'add'); done(cb); },
        removeCSS: function(tabId, details, cb) { css(tabId, details, 'remove'); done(cb); },
        executeScript: function(tabId, details, cb) {
            if (typeof tabId === 'object') { cb = details; details = tabId; tabId = undefined; }
            details = Object.assign({}, details);
            if (details.file) {
                details.code = load(details.file.replace(/^\//, '')) || '';
                delete details.file;
            }
            if (collecting && collecting.tabId === tabId && (details.frameId || 0) === collecting.frameId && details.runAt === 'document_start') {
                collecting.code.push(details.code);
                done(cb, []);
                return;
            }
            post('tabs.executeScript', [tabId, details]).then(r => done(cb, r ? r.r : []));
        },
        sendMessage: function(tabId, msg, options, cb) {
            if (typeof options === 'function') { cb = options; options = {}; }
            post('tabs.sendMessage', [tabId, msg, options || {}]).then(() => done(cb));
        },
        connect: () => ({ name: '', onMessage: new Ev(), onDisconnect: new Ev(), postMessage() {}, disconnect() {} }),
    }, tabsEvents),
    windows: {
        WINDOW_ID_NONE: -1,
        WINDOW_ID_CURRENT: -2,
        get: local(id => ({ id: 1, focused: true, type: 'normal', state: 'normal', incognito: false })),
        getCurrent: local(() => ({ id: 1, focused: true, type: 'normal', state: 'normal', incognito: false })),
        getLastFocused: local(() => ({ id: 1, focused: true, type: 'normal', state: 'normal', incognito: false })),
        create: remote('windows.create'),
        update: local(id => ({ id: 1, focused: true })),
        onFocusChanged: new Ev(),
        onRemoved: new Ev(),
    },
    webNavigation: Object.assign({
        getFrame: remote('nav.getFrame'),
        getAllFrames: remote('nav.getAllFrames'),
    }, navEvents),
    webRequest,
    browserAction: {
        setBadgeText: remote('badge.text'),
        setBadgeBackgroundColor: local(() => undefined),
        setBadgeTextColor: local(() => undefined),
        setIcon: local(() => undefined),
        setTitle: local(() => undefined),
        enable: local(() => undefined),
        disable: local(() => undefined),
        onClicked: new Ev(),
    },
    contextMenus: {
        create: () => 0,
        update: local(() => undefined),
        remove: local(() => undefined),
        removeAll: local(() => undefined),
        onClicked: new Ev(),
    },
    privacy: {
        network: { networkPredictionEnabled: setting(), webRTCIPHandlingPolicy: setting() },
        websites: { hyperlinkAuditingEnabled: setting() },
    },
    alarms: {
        create: function(...args) { const cb = callback(args); createAlarm(...args); done(cb); },
        clear: function(name, cb) { done(cb, clearAlarm(name)); },
        clearAll: function(cb) { for (const n of Array.from(alarms.keys())) { clearAlarm(n); } done(cb, true); },
        get: function(name, cb) { const a = alarms.get(name || ''); done(cb, a ? { name: a.name, scheduledTime: a.scheduledTime, periodInMinutes: a.periodInMinutes } : undefined); },
        getAll: function(cb) { done(cb, Array.from(alarms.values()).map(a => ({ name: a.name, scheduledTime: a.scheduledTime, periodInMinutes: a.periodInMinutes }))); },
        onAlarm,
    },
    commands: { onCommand: new Ev(), getAll: local(() => []) },
    i18n: {
        getMessage,
        getUILanguage: () => navigator.language || 'en',
        detectLanguage: local(() => ({ languages: [] })),
    },
    extension: { inIncognitoContext: false, isAllowedIncognitoAccess: local(() => false) },
    management: { getSelf: local(() => ({ installType: 'normal', id: 'mimir' })) },
};
function css(tabId, details, op) {
    post('tabs.css', [tabId, { op, code: details.code || '', frameId: details.frameId, allFrames: !!details.allFrames }]);
}
self.chrome = chrome;
self.browser = undefined;
let replies = [];
let replyTimer = 0;
function reply(item) {
    replies.push(item);
    if (replyTimer) { return; }
    replyTimer = 1;
    Promise.resolve().then(() => {
        replyTimer = 0;
        const batch = replies;
        replies = [];
        post('replies', batch);
    });
}
function webRequestEvent(e) {
    const ev = webRequest[e.n];
    if (!ev) { return; }
    const r = ev.fire(Object.assign({}, e.d));
    if (e.id) {
        reply({ k: 'wr', id: e.id, r: r && typeof r === 'object' ? { cancel: !!r.cancel, redirectUrl: r.redirectUrl } : null });
    }
}
function navEvent(e) {
    const d = e.d;
    if (e.id) {
        collecting = { tabId: d.tabId, frameId: d.frameId, code: [] };
        try { navEvents[e.n].fire(d); } finally {
            const code = collecting.code;
            collecting = null;
            reply({ k: 'nav', id: e.id, r: code });
        }
        return;
    }
    navEvents[e.n].fire(d);
}
function messageEvent(e) {
    let answered = false;
    const send = (r) => {
        if (answered) { return; }
        answered = true;
        reply({ k: 'msg', id: e.id, r: r === undefined ? null : r });
    };
    let async = false;
    for (const f of onMessage.l.slice()) {
        try {
            if (f(e.msg, e.sender, send) === true) { async = true; }
        } catch (x) {
            console.error(x);
        }
    }
    if (!async) { send(undefined); }
}
function handle(e) {
    switch (e.t) {
    case 'wr': webRequestEvent(e); break;
    case 'nav': navEvent(e); break;
    case 'msg': messageEvent(e); break;
    case 'tabs': tabsEvents[e.n] && tabsEvents[e.n].fire(...e.a); break;
    case 'win': chrome.windows[e.n] && chrome.windows[e.n].fire(...e.a); break;
    }
}
async function pump() {
    for (;;) {
        let events = null;
        try {
            const r = await realFetch(H + 'poll?ctx=' + CTX);
            events = await r.json();
        } catch (e) {
            await new Promise(ok => setTimeout(ok, 500));
            continue;
        }
        for (const e of events || []) {
            try { handle(e); } catch (x) { console.error(x); }
        }
    }
}
self.addEventListener('load', () => { post('ready', {}); pump(); });
})();
