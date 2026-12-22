// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

(function (config, scope) {
'use strict';
const G = scope || self;
const KIND = config.kind;
const CONTENT = KIND === 'content';
const BASE = 'mimir-ext://' + config.host + '/';
const H = CONTENT ? 'mimir-ext://host/__mimir/' : BASE + '__mimir/';
const XHR = G.XMLHttpRequest;
const realFetch = G.fetch.bind(G);
const stringify = JSON.stringify;
const parse = JSON.parse;
const ctx = config.ctx;
const firefox = !!config.firefox;
const manifest = config.manifest || {};
const messages = config.messages || {};

function post(m, a) {
    const body = stringify({ ctx, m, a });
    const request = CONTENT ? realFetch(H + 'call?d=' + encodeURIComponent(body)) : realFetch(H + 'call', { method: 'POST', body });
    return request.then(r => r.json()).catch(() => ({ e: 'The extension host could not be reached.' }));
}
function call(m, ...a) {
    return post(m, a).then(r => {
        if (r && r.e) { throw new Error(r.e); }
        return r ? r.r : undefined;
    });
}

class Ev {
    constructor() { this.l = []; }
    addListener(f, ...extra) { if (typeof f === 'function' && !this.l.some(x => x.f === f)) { this.l.push({ f, extra }); } }
    removeListener(f) { this.l = this.l.filter(x => x.f !== f); }
    hasListener(f) { return this.l.some(x => x.f === f); }
    hasListeners() { return this.l.length !== 0; }
    getRules(...a) { const cb = typeof a[a.length - 1] === 'function' ? a.pop() : null; if (cb) { cb([]); } return Promise.resolve([]); }
    addRules(...a) { const cb = typeof a[a.length - 1] === 'function' ? a.pop() : null; if (cb) { cb([]); } return Promise.resolve([]); }
    removeRules(...a) { const cb = typeof a[a.length - 1] === 'function' ? a.pop() : null; if (cb) { cb(); } return Promise.resolve(); }
    fire(...a) {
        const out = [];
        for (const x of this.l.slice()) {
            try { out.push(x.f(...a)); } catch (e) { console.error(e); }
        }
        return out;
    }
}
const events = Object.create(null);
function ev(name) {
    if (!events[name]) { events[name] = new Ev(); }
    return events[name];
}

const runtime = {};
let lastError;
Object.defineProperty(runtime, 'lastError', { get: () => lastError, enumerable: true, configurable: true });
function done(cb, value, error) {
    lastError = error ? { message: String(error && error.message || error) } : undefined;
    try { cb(value); } catch (e) { console.error(e); }
    lastError = undefined;
}
function wrap(fn) {
    return function (...args) {
        const cb = typeof args[args.length - 1] === 'function' ? args.pop() : null;
        let p;
        try { p = Promise.resolve(fn(...args)); } catch (e) { p = Promise.reject(e); }
        if (cb) {
            p.then(v => done(cb, v), e => done(cb, undefined, e));
            return undefined;
        }
        return p;
    };
}
function remote(m, shape) {
    return wrap((...args) => call(m, ...(shape ? shape(...args) : args)));
}
function value(v) { return wrap(() => v); }

function getURL(path) {
    path = String(path === undefined ? '' : path);
    if (/^[a-z-]+:/i.test(path)) { return path; }
    return BASE + path.replace(/^\//, '');
}
function getMessage(name, subs) {
    if (typeof name !== 'string') { return ''; }
    const key = name.toLowerCase();
    if (key === '@@extension_id') { return config.id; }
    if (key === '@@ui_locale') { return config.lang; }
    if (key === '@@bidi_dir') { return 'ltr'; }
    if (key === '@@bidi_reversed_dir') { return 'rtl'; }
    if (key === '@@bidi_start_edge') { return 'left'; }
    if (key === '@@bidi_end_edge') { return 'right'; }
    const entry = messages[key];
    if (!entry || typeof entry.message !== 'string') { return ''; }
    const list = subs === undefined || subs === null ? [] : Array.isArray(subs) ? subs : [subs];
    const fill = text => text.replace(/\$(\d)/g, (m, n) => list[n - 1] !== undefined ? String(list[n - 1]) : '');
    let text = entry.message;
    if (entry.placeholders) {
        const holders = {};
        for (const k of Object.keys(entry.placeholders)) { holders[k.toLowerCase()] = entry.placeholders[k]; }
        text = text.replace(/\$([a-zA-Z0-9_@]+)\$/g, (m, n) => {
            const p = holders[n.toLowerCase()];
            return p && typeof p.content === 'string' ? fill(p.content) : m;
        });
    }
    text = fill(text);
    return text.replace(/\$\$/g, '$');
}

const messageListeners = ev('runtime.onMessage');
const connectListeners = ev('runtime.onConnect');
const ports = new Map();
function makePort(name, sender, id) {
    const port = {
        name: name || '',
        sender,
        onMessage: new Ev(),
        onDisconnect: new Ev(),
        _id: id,
        _queue: [],
        _closed: false,
        postMessage(msg) {
            if (port._closed) { throw new Error('Attempting to use a disconnected port object'); }
            const copy = msg === undefined ? null : parse(stringify(msg));
            if (port._id === undefined) { port._queue.push(copy); return; }
            call('port.post', port._id, copy).catch(() => {});
        },
        disconnect() {
            if (port._closed) { return; }
            port._closed = true;
            if (port._id !== undefined) { ports.delete(port._id); call('port.close', port._id).catch(() => {}); }
        },
    };
    if (id !== undefined) { ports.set(id, port); }
    return port;
}
function connect(target, info) {
    const name = info && info.name || '';
    const port = makePort(name);
    call('port.open', name, target || null).then(r => {
        if (!r || !r.count) {
            port._closed = true;
            lastError = { message: 'Could not establish connection. Receiving end does not exist.' };
            try { port.onDisconnect.fire(port); } finally { lastError = undefined; }
            if (r && r.port !== undefined) { call('port.close', r.port).catch(() => {}); }
            return;
        }
        port._id = r.port;
        ports.set(r.port, port);
        if (port._closed) { call('port.close', r.port).catch(() => {}); return; }
        for (const m of port._queue) { call('port.post', r.port, m).catch(() => {}); }
        port._queue = [];
    }, () => {
        port._closed = true;
        port.onDisconnect.fire(port);
    });
    return port;
}

function sendMessageCommon(kind, prefix, args) {
    const cb = typeof args[args.length - 1] === 'function' ? args.pop() : null;
    let p;
    if (kind === 'runtime') {
        let message = args[0];
        if (args.length >= 2 && (typeof args[0] === 'string' || args[0] === null || args[0] === undefined) && args.length !== 1) {
            message = args[1];
        }
        p = call('runtime.sendMessage', message === undefined ? null : parse(stringify(message)));
    } else {
        p = call('tabs.sendMessage', args[0], args[1] === undefined ? null : parse(stringify(args[1])), args[2] || {});
    }
    p = p.then(r => {
        if (r && r.none) {
            if (cb) { throw new Error('The message port closed before a response was received.'); }
            return undefined;
        }
        return r ? r.r : undefined;
    });
    if (cb) {
        p.then(v => done(cb, v === null ? undefined : v), e => {
            const quiet = /port closed before a response/.test(String(e && e.message));
            done(cb, undefined, quiet && !cb.length ? null : e);
        });
        return undefined;
    }
    return p.then(v => v === null ? undefined : v);
}

function deliverMessage(e) {
    let answered = false;
    const reply = (r, handled) => {
        if (answered) { return; }
        answered = true;
        let copy = null;
        try { copy = r === undefined ? null : parse(stringify(r)); } catch (x) { }
        call('reply', e.id, copy, handled).catch(() => {});
    };
    const sendResponse = r => reply(r, true);
    let async = false;
    for (const x of messageListeners.l.slice()) {
        let r;
        try { r = x.f(e.msg, e.sender, sendResponse); } catch (err) { console.error(err); continue; }
        if (r === true) { async = true; }
        else if (r && typeof r.then === 'function') {
            async = true;
            r.then(v => reply(v, true), err => reply(null, true));
        }
    }
    if (!async) { reply(null, false); }
}

function storageArea(area) {
    const op = name => wrap((...a) => call('storage', area, name, a[0] === undefined ? null : a[0]));
    return {
        get: op('get'),
        set: wrap(items => call('storage', area, 'set', items ? parse(stringify(items)) : {})),
        remove: op('remove'),
        clear: op('clear'),
        getBytesInUse: op('bytes'),
        getKeys: op('keys'),
        setAccessLevel: value(undefined),
        onChanged: ev('storage.' + area + '.onChanged'),
        QUOTA_BYTES: area === 'sync' ? 102400 : 10485760,
        QUOTA_BYTES_PER_ITEM: 8192,
        MAX_ITEMS: 512,
        MAX_WRITE_OPERATIONS_PER_HOUR: 1800,
        MAX_WRITE_OPERATIONS_PER_MINUTE: 120,
    };
}

function actionApi(prefix) {
    const set = field => remote('action.set', d => [field, d || {}]);
    const get = field => remote('action.get', d => [field, d || {}]);
    return {
        setBadgeText: set('badgeText'),
        getBadgeText: get('badgeText'),
        setBadgeBackgroundColor: set('badgeColor'),
        getBadgeBackgroundColor: get('badgeColor'),
        setBadgeTextColor: set('badgeTextColor'),
        getBadgeTextColor: get('badgeTextColor'),
        setTitle: set('title'),
        getTitle: get('title'),
        setPopup: set('popup'),
        getPopup: get('popup'),
        setIcon: wrap(d => {
            d = Object.assign({}, d || {});
            const bg = manifest.background || {};
            const base = KIND === 'bg' ? BASE + String(bg.service_worker || (bg.scripts || [])[0] || bg.page || '').replace(/^\//, '') : location.href;
            const fix = p => { try { return decodeURIComponent(new URL(p, base).pathname); } catch (e) { return p; } };
            if (typeof d.path === 'string') { d.path = fix(d.path); }
            else if (d.path && typeof d.path === 'object') { const out = {}; for (const k of Object.keys(d.path)) { out[k] = fix(d.path[k]); } d.path = out; }
            if (d.imageData) {
                const img = d.imageData;
                const pick = img && img.data ? img : img && (img['32'] || img['38'] || img['19'] || img['16'] || Object.values(img)[0]);
                try {
                    const c = document.createElement('canvas');
                    c.width = pick.width; c.height = pick.height;
                    c.getContext('2d').putImageData(pick, 0, 0);
                    d.dataUrl = c.toDataURL();
                } catch (e) { }
                delete d.imageData;
            }
            return call('action.set', 'icon', d);
        }),
        enable: remote('action.set', t => ['enable', t === undefined ? {} : { tabId: t }]),
        disable: remote('action.set', t => ['disable', t === undefined ? {} : { tabId: t }]),
        isEnabled: remote('action.get', t => ['enabled', t === undefined ? {} : { tabId: t }]),
        show: remote('action.set', t => ['enable', { tabId: t }]),
        hide: remote('action.set', t => ['disable', { tabId: t }]),
        openPopup: remote('action.openPopup'),
        getUserSettings: value({ isOnToolbar: true }),
        onClicked: ev(prefix + '.onClicked'),
        onUserSettingsChanged: new Ev(),
    };
}

function serializeFunc(details) {
    const d = Object.assign({}, details || {});
    if (typeof d.func === 'function') { d.func = d.func.toString(); }
    if (typeof d.function === 'function') { d.func = d.function.toString(); delete d.function; }
    return d;
}

const ResourceType = {};
for (const t of ['main_frame', 'sub_frame', 'stylesheet', 'script', 'image', 'font', 'object', 'xmlhttprequest', 'ping', 'csp_report', 'media', 'websocket', 'webtransport', 'webbundle', 'other']) {
    ResourceType[t.toUpperCase()] = t;
}

const alarms = new Map();
function alarmCreate(name, info) {
    if (typeof name === 'object' && name !== null) { info = name; name = ''; }
    name = name || '';
    info = info || {};
    alarmClear(name);
    const now = Date.now();
    const when = info.when || now + (info.delayInMinutes !== undefined ? info.delayInMinutes : info.periodInMinutes || 0) * 60000;
    const alarm = { name, scheduledTime: when, periodInMinutes: info.periodInMinutes };
    const fire = () => {
        ev('alarms.onAlarm').fire({ name, scheduledTime: alarm.scheduledTime, periodInMinutes: alarm.periodInMinutes });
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
function alarmClear(name) {
    const alarm = alarms.get(name || '');
    if (!alarm) { return false; }
    clearTimeout(alarm.timer);
    alarms.delete(name || '');
    return true;
}
const alarmInfo = a => ({ name: a.name, scheduledTime: a.scheduledTime, periodInMinutes: a.periodInMinutes });

function setting() {
    return { get: value({ value: false, levelOfControl: 'not_controllable' }), set: value(undefined), clear: value(undefined), onChange: new Ev() };
}

function menus() {
    return {
        create(props, cb) {
            props = Object.assign({}, props || {});
            if (typeof props.onclick === 'function') {
                const handler = props.onclick;
                ev('contextMenus.onClicked').addListener((info, tab) => { if (info.menuItemId === props.id) { handler(info, tab); } });
                delete props.onclick;
            }
            if (props.id === undefined) { props.id = 'mimir' + Math.random().toString(36).slice(2); }
            call('menus.create', props).then(() => { if (typeof cb === 'function') { done(cb); } }, e => { if (typeof cb === 'function') { done(cb, undefined, e); } });
            return props.id;
        },
        update: remote('menus.update'),
        remove: remote('menus.remove'),
        removeAll: remote('menus.removeAll'),
        refresh: value(undefined),
        onClicked: ev('contextMenus.onClicked'),
        onShown: new Ev(),
        onHidden: new Ev(),
        ContextType: { ALL: 'all', PAGE: 'page', FRAME: 'frame', SELECTION: 'selection', LINK: 'link', EDITABLE: 'editable', IMAGE: 'image', VIDEO: 'video', AUDIO: 'audio', LAUNCHER: 'launcher', BROWSER_ACTION: 'browser_action', PAGE_ACTION: 'page_action', ACTION: 'action' },
        ItemType: { NORMAL: 'normal', CHECKBOX: 'checkbox', RADIO: 'radio', SEPARATOR: 'separator' },
        ACTION_MENU_TOP_LEVEL_LIMIT: 6,
    };
}

function dnr() {
    const r = name => remote('dnr.' + name);
    return {
        updateDynamicRules: r('updateDynamicRules'),
        getDynamicRules: r('getDynamicRules'),
        updateSessionRules: r('updateSessionRules'),
        getSessionRules: r('getSessionRules'),
        updateEnabledRulesets: r('updateEnabledRulesets'),
        getEnabledRulesets: r('getEnabledRulesets'),
        updateStaticRules: r('updateStaticRules'),
        getDisabledRuleIds: r('getDisabledRuleIds'),
        getAvailableStaticRuleCount: r('getAvailableStaticRuleCount'),
        isRegexSupported: r('isRegexSupported'),
        testMatchOutcome: r('testMatchOutcome'),
        getMatchedRules: r('getMatchedRules'),
        setExtensionActionOptions: r('setExtensionActionOptions'),
        onRuleMatchedDebug: new Ev(),
        MAX_NUMBER_OF_RULES: 30000,
        MAX_NUMBER_OF_DYNAMIC_RULES: 30000,
        MAX_NUMBER_OF_UNSAFE_DYNAMIC_RULES: 5000,
        MAX_NUMBER_OF_SESSION_RULES: 5000,
        MAX_NUMBER_OF_UNSAFE_SESSION_RULES: 5000,
        MAX_NUMBER_OF_DYNAMIC_AND_SESSION_RULES: 5000,
        MAX_NUMBER_OF_REGEX_RULES: 1000,
        MAX_NUMBER_OF_STATIC_RULESETS: 100,
        MAX_NUMBER_OF_ENABLED_STATIC_RULESETS: 50,
        GUARANTEED_MINIMUM_STATIC_RULES: 30000,
        DYNAMIC_RULESET_ID: '_dynamic',
        SESSION_RULESET_ID: '_session',
        MAX_GETMATCHEDRULES_CALLS_PER_INTERVAL: 20,
        GETMATCHEDRULES_QUOTA_INTERVAL: 10,
        RuleActionType: { BLOCK: 'block', REDIRECT: 'redirect', ALLOW: 'allow', UPGRADE_SCHEME: 'upgradeScheme', MODIFY_HEADERS: 'modifyHeaders', ALLOW_ALL_REQUESTS: 'allowAllRequests' },
        ResourceType,
        HeaderOperation: { APPEND: 'append', SET: 'set', REMOVE: 'remove' },
        DomainType: { FIRST_PARTY: 'firstParty', THIRD_PARTY: 'thirdParty' },
    };
}

const api = {};
api.runtime = Object.assign(runtime, {
    id: config.id,
    getURL,
    getManifest: () => parse(stringify(manifest)),
    sendMessage: (...a) => sendMessageCommon('runtime', 'runtime', a),
    onMessage: messageListeners,
    onMessageExternal: new Ev(),
    connect: (a, b) => connect(null, typeof a === 'string' ? b : a),
    connectNative: name => {
        const port = makePort(name);
        call('native.connect', name).then(r => {
            port._id = r.port;
            ports.set(r.port, port);
            if (port._closed) { call('port.close', r.port).catch(() => {}); return; }
            for (const m of port._queue) { call('port.post', r.port, m).catch(() => {}); }
            port._queue = [];
        }, e => {
            port._closed = true;
            lastError = { message: String(e && e.message || e) };
            port.error = { message: lastError.message };
            try { port.onDisconnect.fire(port); } finally { lastError = undefined; }
        });
        return port;
    },
    sendNativeMessage: remote('native.send'),
    onConnect: connectListeners,
    onConnectExternal: new Ev(),
    onInstalled: ev('runtime.onInstalled'),
    onStartup: ev('runtime.onStartup'),
    onSuspend: new Ev(),
    onSuspendCanceled: new Ev(),
    onUpdateAvailable: new Ev(),
    onRestartRequired: new Ev(),
    onUserScriptMessage: new Ev(),
    onUserScriptConnect: new Ev(),
    getPlatformInfo: value({ os: navigator.platform && /win/i.test(navigator.platform) ? 'win' : 'linux', arch: 'x86-64', nacl_arch: 'x86-64' }),
    getBrowserInfo: value({ name: 'Mimir', vendor: 'Syluxium Industries', version: '1', buildID: '1' }),
    setUninstallURL: value(undefined),
    requestUpdateCheck: value({ status: 'no_update' }),
    openOptionsPage: remote('runtime.openOptionsPage'),
    reload: () => { call('runtime.reload').catch(() => {}); },
    getBackgroundPage: wrap(() => KIND === 'bg' ? G : null),
    getContexts: value([]),
    getPackageDirectoryEntry: wrap(() => { throw new Error('Not supported.'); }),
    PlatformOs: { MAC: 'mac', WIN: 'win', ANDROID: 'android', CROS: 'cros', LINUX: 'linux', OPENBSD: 'openbsd', FUCHSIA: 'fuchsia' },
    OnInstalledReason: { INSTALL: 'install', UPDATE: 'update', CHROME_UPDATE: 'chrome_update', SHARED_MODULE_UPDATE: 'shared_module_update' },
    ContextType: { TAB: 'TAB', POPUP: 'POPUP', BACKGROUND: 'BACKGROUND', OFFSCREEN_DOCUMENT: 'OFFSCREEN_DOCUMENT', SIDE_PANEL: 'SIDE_PANEL' },
});
api.i18n = {
    getMessage,
    getUILanguage: () => String(config.lang || 'en_US').replace('_', '-'),
    getAcceptLanguages: value([String(config.lang || 'en_US').replace('_', '-'), 'en']),
    detectLanguage: value({ isReliable: false, languages: [] }),
};
api.storage = {
    local: storageArea('local'),
    sync: storageArea('sync'),
    session: storageArea('session'),
    managed: storageArea('managed'),
    onChanged: ev('storage.onChanged'),
    AccessLevel: { TRUSTED_CONTEXTS: 'TRUSTED_CONTEXTS', TRUSTED_AND_UNTRUSTED_CONTEXTS: 'TRUSTED_AND_UNTRUSTED_CONTEXTS' },
};
api.extension = {
    getURL,
    inIncognitoContext: false,
    isAllowedIncognitoAccess: value(false),
    isAllowedFileSchemeAccess: value(false),
    getBackgroundPage: () => KIND === 'bg' ? G : null,
    getViews: () => [],
    sendMessage: (...a) => sendMessageCommon('runtime', 'runtime', a),
    onMessage: messageListeners,
    onRequest: messageListeners,
    sendRequest: (...a) => sendMessageCommon('runtime', 'runtime', a),
};

if (!CONTENT) {
    api.tabs = {
        TAB_ID_NONE: -1,
        TAB_INDEX_NONE: -1,
        query: remote('tabs.query', q => [q || {}]),
        get: remote('tabs.get'),
        getCurrent: remote('tabs.getCurrent'),
        getSelected: remote('tabs.query', () => [{ active: true }]),
        create: remote('tabs.create', p => [p || {}]),
        update: remote('tabs.update'),
        remove: remote('tabs.remove'),
        reload: remote('tabs.reload'),
        duplicate: wrap(id => call('tabs.get', id).then(t => call('tabs.create', { url: t.url }))),
        move: wrap(() => []),
        highlight: wrap(() => ({ id: 1 })),
        group: value(-1),
        ungroup: value(undefined),
        discard: value(undefined),
        goBack: value(undefined),
        goForward: value(undefined),
        getZoom: value(1),
        setZoom: value(undefined),
        getZoomSettings: value({ mode: 'automatic', scope: 'per-origin', defaultZoomFactor: 1 }),
        setZoomSettings: value(undefined),
        detectLanguage: value('und'),
        captureVisibleTab: wrap((windowId, options) => {
            if (typeof windowId === 'object' && windowId !== null) { options = windowId; windowId = null; }
            return call('tabs.capture', windowId === undefined ? null : windowId, options || {});
        }),
        sendMessage: (...a) => sendMessageCommon('tabs', 'tabs', a),
        sendRequest: (...a) => sendMessageCommon('tabs', 'tabs', a),
        connect: (tabId, info) => connect({ tabId, frameId: info && info.frameId }, info),
        executeScript: wrap((tabId, details) => {
            if (typeof tabId === 'object' && tabId !== null) { details = tabId; tabId = undefined; }
            return call('exec', tabId === undefined ? null : tabId, serializeFunc(details)).then(list => (list || []).map(x => x && x.result !== undefined ? x.result : null));
        }),
        insertCSS: wrap((tabId, details) => {
            if (typeof tabId === 'object' && tabId !== null) { details = tabId; tabId = undefined; }
            return call('css', tabId === undefined ? null : tabId, Object.assign({}, details, { op: 'add' }));
        }),
        removeCSS: wrap((tabId, details) => {
            if (typeof tabId === 'object' && tabId !== null) { details = tabId; tabId = undefined; }
            return call('css', tabId === undefined ? null : tabId, Object.assign({}, details, { op: 'remove' }));
        }),
        onCreated: ev('tabs.onCreated'),
        onUpdated: ev('tabs.onUpdated'),
        onRemoved: ev('tabs.onRemoved'),
        onActivated: ev('tabs.onActivated'),
        onActiveChanged: ev('tabs.onActiveChanged'),
        onSelectionChanged: ev('tabs.onSelectionChanged'),
        onHighlighted: new Ev(),
        onMoved: new Ev(),
        onAttached: new Ev(),
        onDetached: new Ev(),
        onReplaced: new Ev(),
        onZoomChange: new Ev(),
        TabStatus: { LOADING: 'loading', COMPLETE: 'complete', UNLOADED: 'unloaded' },
        WindowType: { NORMAL: 'normal', POPUP: 'popup', PANEL: 'panel', APP: 'app', DEVTOOLS: 'devtools' },
    };
    const win = { id: 1, focused: true, top: 0, left: 0, width: 1280, height: 800, incognito: false, type: 'normal', state: 'normal', alwaysOnTop: false };
    const withTabs = (w, info) => info && info.populate ? call('tabs.query', {}).then(t => Object.assign({}, w, { tabs: t })) : Promise.resolve(Object.assign({}, w));
    api.windows = {
        WINDOW_ID_NONE: -1,
        WINDOW_ID_CURRENT: -2,
        get: wrap((id, info) => withTabs(win, info)),
        getCurrent: wrap(info => withTabs(win, info)),
        getLastFocused: wrap(info => withTabs(win, info)),
        getAll: wrap(info => withTabs(win, info).then(w => [w])),
        create: remote('windows.create', p => [p || {}]),
        update: wrap(() => Object.assign({}, win)),
        remove: value(undefined),
        onCreated: new Ev(),
        onRemoved: new Ev(),
        onFocusChanged: new Ev(),
        onBoundsChanged: new Ev(),
        WindowType: { NORMAL: 'normal', POPUP: 'popup', PANEL: 'panel', APP: 'app', DEVTOOLS: 'devtools' },
        WindowState: { NORMAL: 'normal', MINIMIZED: 'minimized', MAXIMIZED: 'maximized', FULLSCREEN: 'fullscreen', LOCKED_FULLSCREEN: 'locked_fullscreen' },
        CreateType: { NORMAL: 'normal', POPUP: 'popup', PANEL: 'panel' },
    };
    api.scripting = {
        executeScript: wrap(injection => {
            const t = injection.target || {};
            const d = serializeFunc(injection);
            d.frameIds = t.frameIds;
            d.allFrames = !!t.allFrames;
            if (!t.frameIds && !t.allFrames) { d.frameId = 0; }
            delete d.target;
            return call('exec', t.tabId, d).then(list => (list || []).map(x => ({ frameId: x ? x.frameId : 0, result: x ? x.result : null, documentId: 'mimir' })));
        }),
        insertCSS: wrap(injection => {
            const t = injection.target || {};
            return call('css', t.tabId, { code: injection.css, files: injection.files, frameIds: t.frameIds, allFrames: !!t.allFrames, frameId: t.frameIds || t.allFrames ? undefined : 0, op: 'add' });
        }),
        removeCSS: wrap(injection => {
            const t = injection.target || {};
            return call('css', t.tabId, { code: injection.css, files: injection.files, frameIds: t.frameIds, allFrames: !!t.allFrames, frameId: t.frameIds || t.allFrames ? undefined : 0, op: 'remove' });
        }),
        registerContentScripts: remote('scripting.register'),
        updateContentScripts: remote('scripting.update'),
        getRegisteredContentScripts: remote('scripting.getRegistered', f => [f || {}]),
        unregisterContentScripts: remote('scripting.unregister', f => [f || {}]),
        ExecutionWorld: { ISOLATED: 'ISOLATED', MAIN: 'MAIN' },
        StyleOrigin: { AUTHOR: 'AUTHOR', USER: 'USER' },
    };
    api.action = actionApi('action');
    api.browserAction = actionApi('browserAction');
    api.pageAction = actionApi('pageAction');
    api.contextMenus = menus();
    api.menus = api.contextMenus;
    api.alarms = {
        create: wrap((name, info) => { alarmCreate(name, info); }),
        clear: wrap(name => alarmClear(name)),
        clearAll: wrap(() => { for (const n of Array.from(alarms.keys())) { alarmClear(n); } return true; }),
        get: wrap(name => { const a = alarms.get(name || ''); return a ? alarmInfo(a) : undefined; }),
        getAll: wrap(() => Array.from(alarms.values()).map(alarmInfo)),
        onAlarm: ev('alarms.onAlarm'),
    };
    api.notifications = {
        create: remote('notifications.create', (id, options) => typeof id === 'object' ? ['', id] : [id || '', options || {}]),
        update: value(true),
        clear: remote('notifications.clear'),
        getAll: remote('notifications.getAll'),
        getPermissionLevel: value('granted'),
        onClicked: ev('notifications.onClicked'),
        onClosed: ev('notifications.onClosed'),
        onButtonClicked: ev('notifications.onButtonClicked'),
        onShown: new Ev(),
        onPermissionLevelChanged: new Ev(),
        TemplateType: { BASIC: 'basic', IMAGE: 'image', LIST: 'list', PROGRESS: 'progress' },
    };
    api.permissions = {
        getAll: remote('permissions.getAll'),
        contains: remote('permissions.contains'),
        request: remote('permissions.request'),
        remove: remote('permissions.remove'),
        addHostAccessRequest: value(undefined),
        removeHostAccessRequest: value(undefined),
        onAdded: ev('permissions.onAdded'),
        onRemoved: ev('permissions.onRemoved'),
    };
    api.webNavigation = {
        getFrame: remote('nav.getFrame'),
        getAllFrames: remote('nav.getAllFrames'),
        onBeforeNavigate: ev('webNavigation.onBeforeNavigate'),
        onCommitted: ev('webNavigation.onCommitted'),
        onDOMContentLoaded: ev('webNavigation.onDOMContentLoaded'),
        onCompleted: ev('webNavigation.onCompleted'),
        onErrorOccurred: ev('webNavigation.onErrorOccurred'),
        onCreatedNavigationTarget: ev('webNavigation.onCreatedNavigationTarget'),
        onReferenceFragmentUpdated: ev('webNavigation.onReferenceFragmentUpdated'),
        onHistoryStateUpdated: ev('webNavigation.onHistoryStateUpdated'),
        onTabReplaced: new Ev(),
    };
    const wrSlots = Object.create(null);
    const wr = name => {
        const e = ev('webRequest.' + name);
        const add = e.addListener.bind(e);
        e.addListener = (f, filter, extra) => {
            if (typeof f !== 'function' || e.hasListener(f)) { return; }
            add(f, filter, extra);
            const list = wrSlots[name] || (wrSlots[name] = []);
            list.push(f);
            call('webRequest.listen', name, filter || {}, Array.isArray(extra) ? extra : []).catch(() => {});
        };
        const remove = e.removeListener.bind(e);
        e.removeListener = f => {
            remove(f);
            const list = wrSlots[name] || [];
            const index = list.indexOf(f);
            if (index >= 0) { list[index] = null; call('webRequest.unlisten', name, index).catch(() => {}); }
        };
        return e;
    };
    G.__mimirWebRequest = (e) => {
        const list = wrSlots[e.n] || [];
        let result = null;
        for (const index of e.idx || []) {
            const f = list[index];
            if (!f) { continue; }
            let r;
            try { r = f(Object.assign({}, e.d)); } catch (x) { console.error(x); continue; }
            if (r && typeof r === 'object') {
                if (r.cancel) { result = { cancel: true }; break; }
                if (r.redirectUrl && !(result && result.redirectUrl)) { result = Object.assign(result || {}, { redirectUrl: r.redirectUrl }); }
                if (Array.isArray(r.requestHeaders)) { result = Object.assign(result || {}, { requestHeaders: r.requestHeaders.map(h => ({ name: String(h.name), value: h.value !== undefined ? String(h.value) : (h.binaryValue ? String.fromCharCode(...h.binaryValue) : '') })) }); e.d.requestHeaders = result.requestHeaders; }
                if (Array.isArray(r.responseHeaders)) { result = Object.assign(result || {}, { responseHeaders: r.responseHeaders.map(h => ({ name: String(h.name), value: h.value !== undefined ? String(h.value) : (h.binaryValue ? String.fromCharCode(...h.binaryValue) : '') })) }); e.d.responseHeaders = result.responseHeaders; }
            }
        }
        if (e.id) { call('reply', e.id, result, true).catch(() => {}); }
    };
    const opts = list => { const out = {}; for (const k of list) { out[k] = k.toLowerCase().replace(/_([a-z])/g, (m, c) => c.toUpperCase()); } return out; };
    api.webRequest = {
        ResourceType,
        OnBeforeRequestOptions: opts(['BLOCKING', 'REQUEST_BODY', 'EXTRA_HEADERS']),
        OnBeforeSendHeadersOptions: opts(['REQUEST_HEADERS', 'BLOCKING', 'EXTRA_HEADERS']),
        OnSendHeadersOptions: opts(['REQUEST_HEADERS', 'EXTRA_HEADERS']),
        OnHeadersReceivedOptions: opts(['BLOCKING', 'RESPONSE_HEADERS', 'EXTRA_HEADERS']),
        OnAuthRequiredOptions: opts(['RESPONSE_HEADERS', 'BLOCKING', 'ASYNC_BLOCKING', 'EXTRA_HEADERS']),
        OnResponseStartedOptions: opts(['RESPONSE_HEADERS', 'EXTRA_HEADERS']),
        OnBeforeRedirectOptions: opts(['RESPONSE_HEADERS', 'EXTRA_HEADERS']),
        OnCompletedOptions: opts(['RESPONSE_HEADERS', 'EXTRA_HEADERS']),
        OnErrorOccurredOptions: opts(['EXTRA_HEADERS']),
        MAX_HANDLER_BEHAVIOR_CHANGED_CALLS_PER_10_MINUTES: 20,
        handlerBehaviorChanged: value(undefined),
        onBeforeRequest: wr('onBeforeRequest'),
        onBeforeSendHeaders: wr('onBeforeSendHeaders'),
        onSendHeaders: wr('onSendHeaders'),
        onHeadersReceived: wr('onHeadersReceived'),
        onAuthRequired: wr('onAuthRequired'),
        onBeforeRedirect: wr('onBeforeRedirect'),
        onResponseStarted: wr('onResponseStarted'),
        onCompleted: wr('onCompleted'),
        onErrorOccurred: wr('onErrorOccurred'),
        onActionIgnored: new Ev(),
        filterResponseData: () => { throw new Error('filterResponseData is not supported in Mimir yet.'); },
    };
    api.declarativeNetRequest = dnr();
    api.commands = { update: value(undefined), reset: value(undefined), openShortcutSettings: value(undefined), getAll: wrap(() => Object.keys(manifest.commands || {}).map(name => ({ name, description: (manifest.commands[name] || {}).description || '', shortcut: '' }))), onCommand: ev('commands.onCommand') };
    api.management = {
        getSelf: value({ id: config.id, name: manifest.name, version: manifest.version, enabled: true, type: 'extension', installType: 'normal', mayDisable: true, description: manifest.description || '' }),
        getAll: remote('management.getAll'),
        get: wrap(id => call('management.getAll').then(l => l.find(x => x.id === id))),
        onInstalled: new Ev(),
        onUninstalled: new Ev(),
        onEnabled: new Ev(),
        onDisabled: new Ev(),
    };
    api.privacy = {
        network: { networkPredictionEnabled: setting(), webRTCIPHandlingPolicy: setting(), webRTCMultipleRoutesEnabled: setting(), webRTCNonProxiedUdpEnabled: setting() },
        services: { passwordSavingEnabled: setting(), autofillEnabled: setting(), autofillAddressEnabled: setting(), autofillCreditCardEnabled: setting() },
        websites: { hyperlinkAuditingEnabled: setting(), referrersEnabled: setting(), thirdPartyCookiesAllowed: setting(), doNotTrackEnabled: setting() },
    };
    api.downloads = {
        download: remote('downloads.download'),
        search: value([]),
        pause: value(undefined),
        resume: value(undefined),
        cancel: value(undefined),
        erase: value([]),
        open: value(undefined),
        show: value(undefined),
        showDefaultFolder: value(undefined),
        onCreated: new Ev(),
        onChanged: new Ev(),
        onErased: new Ev(),
        onDeterminingFilename: new Ev(),
    };
    api.idle = { queryState: value('active'), setDetectionInterval: value(undefined), onStateChanged: new Ev() };
    api.power = { requestKeepAwake() {}, releaseKeepAwake() {} };
    api.offscreen = {
        createDocument: remote('offscreen.create'),
        closeDocument: remote('offscreen.close'),
        hasDocument: remote('offscreen.has'),
        Reason: { AUDIO_PLAYBACK: 'AUDIO_PLAYBACK', CLIPBOARD: 'CLIPBOARD', DOM_PARSER: 'DOM_PARSER', DOM_SCRAPING: 'DOM_SCRAPING', BLOBS: 'BLOBS', LOCAL_STORAGE: 'LOCAL_STORAGE', WORKERS: 'WORKERS', IFRAME_SCRIPTING: 'IFRAME_SCRIPTING', USER_MEDIA: 'USER_MEDIA', DISPLAY_MEDIA: 'DISPLAY_MEDIA', WEB_RTC: 'WEB_RTC', TESTING: 'TESTING', MATCH_MEDIA: 'MATCH_MEDIA', GEOLOCATION: 'GEOLOCATION', BATTERY_STATUS: 'BATTERY_STATUS' },
    };
    api.sidePanel = {
        setOptions: remote('side.set', o => [o || {}]),
        getOptions: remote('side.get', o => [o || {}]),
        setPanelBehavior: remote('side.set', o => [o || {}]),
        getPanelBehavior: wrap(() => call('side.get', {}).then(r => ({ openPanelOnActionClick: !!r.openPanelOnActionClick }))),
        open: remote('side.open'),
        onOpened: new Ev(),
        onClosed: new Ev(),
    };
    api.sidebarAction = {
        setPanel: remote('side.set', o => [o || {}]),
        getPanel: wrap(o => call('side.get', o || {}).then(r => r.panel || '')),
        open: remote('side.open'),
        close: value(undefined),
        toggle: remote('side.open'),
        isOpen: value(false),
        setTitle: value(undefined),
        getTitle: wrap(() => manifest.name),
        setIcon: value(undefined),
    };
    api.tts = { speak: value(undefined), stop() {}, isSpeaking: value(false), getVoices: value([]), onEvent: new Ev() };
    api.fontSettings = { getFontList: value([]) };
    api.identity = { getRedirectURL: p => 'https://' + config.host + '.chromiumapp.org/' + (p || ''), launchWebAuthFlow: wrap(() => { throw new Error('Signing in through an extension is not supported in Mimir yet.'); }), getAuthToken: wrap(() => { throw new Error('Not supported.'); }) };
    api.cookies = { get: remote('cookies.get'), getAll: remote('cookies.getAll', d => [d || {}]), set: remote('cookies.set'), remove: remote('cookies.remove'), getAllCookieStores: remote('cookies.stores', () => [{}]), onChanged: ev('cookies.onChanged'), SameSiteStatus: { NO_RESTRICTION: 'no_restriction', LAX: 'lax', STRICT: 'strict', UNSPECIFIED: 'unspecified' }, OnChangedCause: { EVICTED: 'evicted', EXPIRED: 'expired', EXPLICIT: 'explicit', EXPIRED_OVERWRITE: 'expired_overwrite', OVERWRITE: 'overwrite' } };
    api.history = { search: remote('history.search', q => [q || {}]), getVisits: remote('history.getVisits'), addUrl: remote('history.addUrl'), deleteUrl: remote('history.deleteUrl'), deleteRange: remote('history.deleteRange'), deleteAll: remote('history.deleteAll'), onVisited: ev('history.onVisited'), onVisitRemoved: ev('history.onVisitRemoved'), TransitionType: { LINK: 'link', TYPED: 'typed', AUTO_BOOKMARK: 'auto_bookmark', RELOAD: 'reload' } };
    const bm = name => remote('bookmarks.' + name);
    api.bookmarks = { get: bm('get'), getTree: bm('getTree'), getSubTree: bm('getSubTree'), getChildren: bm('getChildren'), getRecent: bm('getRecent'), search: bm('search'), create: bm('create'), remove: bm('remove'), removeTree: bm('removeTree'), update: bm('update'), move: bm('move'), onCreated: ev('bookmarks.onCreated'), onRemoved: ev('bookmarks.onRemoved'), onChanged: ev('bookmarks.onChanged'), onMoved: ev('bookmarks.onMoved'), onChildrenReordered: new Ev(), onImportBegan: new Ev(), onImportEnded: new Ev(), MAX_WRITE_OPERATIONS_PER_HOUR: 1000000, MAX_SUSTAINED_WRITE_OPERATIONS_PER_MINUTE: 1000000 };
    api.topSites = { get: remote('topSites.get') };
    api.sessions = { getRecentlyClosed: value([]), restore: value(undefined), getDevices: value([]), onChanged: new Ev(), MAX_SESSION_RESULTS: 25 };
    api.search = { query: wrap(q => call('tabs.create', { url: 'https://duckduckgo.com/?q=' + encodeURIComponent(q.text || '') })) };
    api.browsingData = { remove: value(undefined), removeCache: value(undefined), removeCookies: value(undefined), removeHistory: value(undefined), removeLocalStorage: value(undefined), settings: value({ options: {}, dataToRemove: {}, dataRemovalPermitted: {} }) };
    api.contentSettings = {};
    for (const k of ['cookies', 'images', 'javascript', 'location', 'popups', 'notifications', 'microphone', 'camera', 'automaticDownloads', 'clipboard', 'sound']) { api.contentSettings[k] = setting(); }
    api.proxy = { settings: setting(), onProxyError: new Ev(), onRequest: new Ev(), onError: new Ev() };
    const fxRegister = (prefix) => wrap(options => {
        const id = prefix + Math.random().toString(36).slice(2);
        const script = Object.assign({}, options, { id, matches: options.matches || [], excludeMatches: options.excludeMatches, js: options.js || [], css: options.css || [], runAt: options.runAt || 'document_idle', allFrames: !!options.allFrames });
        return call('scripting.register', [script]).then(() => ({ unregister: () => call('scripting.unregister', { ids: [id] }) }));
    });
    api.userScripts = {
        register: wrap(scripts => Array.isArray(scripts) ? call('scripting.register', scripts.map(s => Object.assign({}, s, { world: s.world === 'MAIN' ? 'MAIN' : 'ISOLATED' }))) : fxRegister('us')(scripts)),
        getScripts: remote('scripting.getRegistered', f => [f || {}]),
        unregister: remote('scripting.unregister', f => [f || {}]),
        update: remote('scripting.update'),
        configureWorld: value(undefined),
        getWorldConfigurations: value([]),
        resetWorldConfiguration: value(undefined),
        onBeforeScript: new Ev(),
        ExecutionWorld: { MAIN: 'MAIN', USER_SCRIPT: 'USER_SCRIPT' },
    };
    api.contentScripts = { register: fxRegister('cs') };
    api.devtools = undefined;
    api.dns = { resolve: value({ resultCode: -1, address: '' }) };
    api.system = { cpu: { getInfo: value({ numOfProcessors: navigator.hardwareConcurrency || 4, archName: 'x86_64', modelName: '', features: [], processors: [] }) }, memory: { getInfo: value({ capacity: 8e9, availableCapacity: 4e9 }) }, display: { getInfo: value([]) }, storage: { getInfo: value([]) } };
    api.gcm = { register: wrap(() => { throw new Error('Not supported.'); }), onMessage: new Ev() };
    api.instanceID = { getID: value(config.host) };
    api.theme = { getCurrent: value({}), update: value(undefined), reset: value(undefined), onUpdated: new Ev() };
    api.contextualIdentities = {
        query: remote('identities.query', f => [f || {}]),
        get: remote('identities.get'),
        create: remote('identities.create'),
        update: remote('identities.update'),
        remove: remote('identities.remove'),
        move: remote('identities.move'),
        onCreated: ev('contextualIdentities.onCreated'),
        onRemoved: ev('contextualIdentities.onRemoved'),
        onUpdated: ev('contextualIdentities.onUpdated'),
    };
    api.pkcs11 = undefined;
} else {
    api.runtime.getBackgroundPage = undefined;
    api.runtime.openOptionsPage = remote('runtime.openOptionsPage');
}

function cleanup(o) {
    for (const k of Object.keys(o)) { if (o[k] === undefined) { delete o[k]; } }
    return o;
}
cleanup(api);
cleanup(api.runtime);

function runStorageEvent(e) {
    ev('storage.onChanged').fire(e.changes, e.area);
    ev('storage.' + e.area + '.onChanged').fire(e.changes);
}

function handle(e, runner) {
    switch (e.t) {
    case 'ev': {
        const target = events[e.n];
        if (target) { target.fire(...(e.a || [])); }
        break;
    }
    case 'msg': deliverMessage(e); break;
    case 'wr': if (typeof G.__mimirWebRequest === 'function') { G.__mimirWebRequest(e); } break;
    case 'storage': runStorageEvent(e); break;
    case 'portOpen': {
        const port = makePort(typeof e.name === 'string' ? e.name : '', e.sender, e.port);
        connectListeners.fire(port);
        break;
    }
    case 'portMsg': {
        const port = ports.get(e.port);
        if (port) { port.onMessage.fire(e.msg, port); }
        break;
    }
    case 'portClose': {
        const port = ports.get(e.port);
        if (port && !port._closed) {
            port._closed = true;
            ports.delete(e.port);
            if (e.error) { lastError = { message: e.error }; port.error = { message: e.error }; }
            try { port.onDisconnect.fire(port); } finally { lastError = undefined; }
        }
        break;
    }
    case 'exec':
        if (runner) { runner.exec(e); }
        break;
    case 'css':
        if (runner) { runner.css(e); }
        break;
    }
}

async function pump() {
    for (;;) {
        let list = null;
        try {
            const r = await realFetch(H + 'poll?ctx=' + encodeURIComponent(ctx));
            if (r.status === 410) { return; }
            list = await r.json();
        } catch (e) {
            await new Promise(ok => setTimeout(ok, 1000));
            continue;
        }
        for (const e of list || []) {
            try { handle(e, null); } catch (x) { console.error(x); }
        }
    }
}

if (KIND === 'page') {
    try {
        const x = new XHR();
        x.open('POST', H + 'call', false);
        x.send(stringify({ ctx, m: 'pageInfo', a: [location.href] }));
    } catch (e) { }
}

const out = { api, handle, call, Ev, firefox, config };

if (!CONTENT) {
    try {
        if (typeof G.requestIdleCallback !== 'function') {
            const idle = new Map();
            let next = 1;
            G.requestIdleCallback = function (callback) {
                const handle = next++;
                const start = Date.now();
                idle.set(handle, setTimeout(() => { idle.delete(handle); callback({ didTimeout: false, timeRemaining: () => Math.max(0, 50 - (Date.now() - start)) }); }, 1));
                return handle;
            };
            G.cancelIdleCallback = function (handle) { clearTimeout(idle.get(handle)); idle.delete(handle); };
        }
    } catch (e) { }
    try {
        if (typeof HTMLDocument === 'function' && document instanceof HTMLDocument === false) {
            const base = Function.prototype[Symbol.hasInstance];
            Object.defineProperty(HTMLDocument, Symbol.hasInstance, {
                value: o => base.call(HTMLDocument, o) || (o instanceof Document && o.contentType === 'text/html'),
                configurable: true,
            });
        }
    } catch (e) { }
    try {
        if (typeof G.caches === 'undefined') {
            const stores = new Map();
            const keyOf = r => typeof r === 'string' ? new URL(r, location.href).href : r.url;
            const makeCache = () => {
                const items = new Map();
                return {
                    match: r => Promise.resolve(items.has(keyOf(r)) ? items.get(keyOf(r)).clone() : undefined),
                    matchAll: r => Promise.resolve(r === undefined ? Array.from(items.values()).map(x => x.clone()) : (items.has(keyOf(r)) ? [items.get(keyOf(r)).clone()] : [])),
                    put: (r, response) => { items.set(keyOf(r), response.clone()); return Promise.resolve(); },
                    add: r => fetch(r).then(response => { items.set(keyOf(r), response.clone()); }),
                    addAll: list => Promise.all(list.map(r => fetch(r).then(response => { items.set(keyOf(r), response.clone()); }))).then(() => undefined),
                    delete: r => Promise.resolve(items.delete(keyOf(r))),
                    keys: () => Promise.resolve(Array.from(items.keys()).map(u => new Request(u))),
                };
            };
            G.caches = {
                open: name => { if (!stores.has(name)) { stores.set(name, makeCache()); } return Promise.resolve(stores.get(name)); },
                has: name => Promise.resolve(stores.has(name)),
                delete: name => Promise.resolve(stores.delete(name)),
                keys: () => Promise.resolve(Array.from(stores.keys())),
                match: async r => { for (const c of stores.values()) { const hit = await c.match(r); if (hit) { return hit; } } return undefined; },
            };
        }
        if (!navigator.serviceWorker) {
            const ready = Promise.resolve({ scope: BASE, active: { state: 'activated', postMessage() {} }, update: () => Promise.resolve(), unregister: () => Promise.resolve(true) });
            Object.defineProperty(navigator, 'serviceWorker', { configurable: true, value: { controller: null, ready, register: () => ready, getRegistration: () => ready, getRegistrations: () => ready.then(r => [r]), addEventListener() {}, removeEventListener() {}, startMessages() {}, oncontrollerchange: null, onmessage: null } });
        }
        if (!navigator.locks) {
            const chains = new Map();
            Object.defineProperty(navigator, 'locks', { configurable: true, value: {
                request(name, options, callback) {
                    if (typeof options === 'function') { callback = options; options = {}; }
                    const previous = chains.get(name) || Promise.resolve();
                    const run = previous.catch(() => {}).then(() => callback({ name, mode: (options && options.mode) || 'exclusive' }));
                    chains.set(name, run.catch(() => {}));
                    return run;
                },
                query: () => Promise.resolve({ held: [], pending: [] }),
            } });
        }
        if (!navigator.storage) {
            Object.defineProperty(navigator, 'storage', { configurable: true, value: { estimate: () => Promise.resolve({ usage: 0, quota: 1073741824 }), persist: () => Promise.resolve(true), persisted: () => Promise.resolve(true), getDirectory: () => Promise.reject(new Error('Not supported.')) } });
        }
    } catch (e) { }
    const browserApi = api;
    G.chrome = api;
    G.browser = browserApi;
    if (KIND === 'bg' && config.worker) {
        try {
            const workerBase = BASE + String((manifest.background || {}).service_worker || '').replace(/^\//, '');
            const resolve = u => {
                const text = String(u).replace(/^chrome-extension:\/\/[^/]+\//, BASE).replace(/^moz-extension:\/\/[^/]+\//, BASE);
                return new URL(text, workerBase).href;
            };
            G.importScripts = function (...urls) {
                for (const u of urls) {
                    const href = resolve(u);
                    const x = new XHR();
                    x.open('GET', href, false);
                    x.send();
                    if (x.status !== 200 && x.status !== 0) { throw new Error('Failed to execute importScripts: ' + u + ' could not be loaded.'); }
                    const s = document.createElement('script');
                    s.textContent = x.responseText + '\n//# sourceURL=' + href;
                    (document.head || document.documentElement).appendChild(s);
                    s.remove();
                }
            };
            G.WorkerGlobalScope = G.WorkerGlobalScope || function WorkerGlobalScope() {};
            G.ServiceWorkerGlobalScope = G.ServiceWorkerGlobalScope || function ServiceWorkerGlobalScope() {};
            if (!G.registration) {
                const target = new EventTarget();
                const worker = { scriptURL: workerBase, state: 'activated', postMessage() {}, addEventListener() {}, removeEventListener() {}, onstatechange: null };
                G.registration = Object.assign(target, { scope: BASE, active: worker, installing: null, waiting: null, navigationPreload: { enable: () => Promise.resolve(), disable: () => Promise.resolve(), setHeaderValue: () => Promise.resolve(), getState: () => Promise.resolve({ enabled: false }) }, showNotification: (title, o) => call('notifications.create', '', Object.assign({ title }, o || {})), getNotifications: () => Promise.resolve([]), unregister: () => Promise.resolve(true), update: () => Promise.resolve(), onupdatefound: null });
            }
            G.serviceWorker = G.serviceWorker || G.registration.active;
            G.clients = G.clients || { matchAll: () => Promise.resolve([]), claim: () => Promise.resolve(), get: () => Promise.resolve(undefined), openWindow: url => call('tabs.create', { url }) };
            G.skipWaiting = G.skipWaiting || (() => Promise.resolve());
            G.serviceWorker = G.serviceWorker || { controller: null };
        } catch (e) { }
    }
    pump();
    if (KIND === 'bg') {
        const started = () => {
            if (config.installed) {
                setTimeout(() => ev('runtime.onInstalled').fire(config.installed), 0);
            } else {
                setTimeout(() => ev('runtime.onStartup').fire(), 0);
            }
            if (config.worker) {
                try {
                    for (const name of ['install', 'activate']) {
                        const event = new Event(name);
                        event.waitUntil = p => { Promise.resolve(p).catch(err => console.error(err)); };
                        G.dispatchEvent(event);
                    }
                } catch (e) { }
            }
        };
        if (document.readyState === 'complete') { started(); } else { G.addEventListener('load', started); }
    }
}
return out;
})
