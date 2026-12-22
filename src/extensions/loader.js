// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

(function () {
'use strict';
if (!/^(https?|file|ftp):$/.test(location.protocol)) {
    return;
}
const realWindow = window;
const XHR = realWindow.XMLHttpRequest;
const realFetch = realWindow.fetch.bind(realWindow);
const stringify = JSON.stringify;
const parse = JSON.parse;
const realFunction = realWindow.Function;
const H = 'mimir-ext://host/__mimir/';
function hello() {
    try {
        const x = new XHR();
        x.open('GET', H + 'call?d=' + encodeURIComponent(stringify({ ctx: '', m: 'hello', a: { url: location.href, top: realWindow === realWindow.top } })), false);
        x.send();
        return parse(x.responseText);
    } catch (e) {
        return null;
    }
}
const greeting = hello();
if (!greeting || !greeting.ok || !Array.isArray(greeting.list)) {
    return;
}
const API = __MIMIR_API__;
const native = typeof realWindow.__mimirCompile === 'function' ? realWindow.__mimirCompile : null;
function compile(source) {
    if (native) {
        return native(source);
    }
    return realFunction('return ' + source)();
}
function mainWorld(code) {
    if (native) {
        return native(code);
    }
    return (0, eval)(code);
}
const styleRoot = () => document.head || document.documentElement;
function makeStyles() {
    const styles = new Map();
    let waiting = [];
    let watcher = null;
    function place() {
        const parent = styleRoot();
        if (!parent) { return false; }
        for (const s of waiting) { parent.appendChild(s); }
        waiting = [];
        return true;
    }
    return {
        add(code) {
            if (styles.has(code)) { return; }
            const s = document.createElement('style');
            s.textContent = code;
            styles.set(code, s);
            waiting.push(s);
            if (!place() && !watcher) {
                watcher = new MutationObserver(() => {
                    if (place()) { watcher.disconnect(); watcher = null; }
                });
                watcher.observe(document, { childList: true, subtree: true });
            }
        },
        remove(code) {
            const s = styles.get(code);
            if (!s) { return; }
            styles.delete(code);
            s.remove();
            waiting = waiting.filter(x => x !== s);
        },
    };
}
function makeEnv(chromeApi, firefox) {
    const store = Object.create(null);
    const bound = new Map();
    store.chrome = chromeApi;
    for (const name of ['SVGStyleElement', 'SVGSVGElement', 'CSSLayerBlockRule', 'CSSContainerRule', 'CSSStartingStyleRule', 'CSSScopeRule']) {
        if (typeof realWindow[name] === 'undefined') { store[name] = function () {}; }
    }
    store.browser = chromeApi;
    store.cloneInto = (value, target, options) => {
        if (typeof value === 'function') { return value; }
        try { return realWindow.structuredClone ? realWindow.structuredClone(value) : parse(stringify(value)); } catch (e) { return value; }
    };
    store.exportFunction = (fn, target, options) => {
        if (options && options.defineAs && target) { try { target[options.defineAs] = fn; } catch (e) { } }
        return fn;
    };
    store.XPCNativeWrapper = value => value;
    let env = null;
    const selfNames = new Set(['window', 'self', 'globalThis', 'frames']);
    env = new Proxy(store, {
        get(t, k) {
            if (k === Symbol.unscopables) { return undefined; }
            if (k in t) { return t[k]; }
            if (selfNames.has(k)) { return env; }
            if ((k === 'top' || k === 'parent') && realWindow[k] === realWindow) { return env; }
            if (k === 'wrappedJSObject') { return realWindow; }
            const v = realWindow[k];
            if (typeof v === 'function' && typeof k === 'string' && /^[a-z]/.test(k)) {
                let b = bound.get(k);
                if (!b || b.original !== v) {
                    b = { original: v, fn: v.bind(realWindow) };
                    bound.set(k, b);
                }
                return b.fn;
            }
            return v;
        },
        set(t, k, v) {
            if (k in t || !(k in realWindow)) { t[k] = v; } else { realWindow[k] = v; }
            return true;
        },
        has(t, k) {
            if (k === Symbol.unscopables) { return false; }
            return k in t || selfNames.has(k) || k in realWindow;
        },
        deleteProperty(t, k) { delete t[k]; return true; },
        getOwnPropertyDescriptor(t, k) {
            if (k in t) { return Object.getOwnPropertyDescriptor(t, k); }
            const d = Object.getOwnPropertyDescriptor(realWindow, k);
            if (d) { d.configurable = true; }
            return d;
        },
        ownKeys(t) { return Array.from(new Set([...Reflect.ownKeys(t), ...Reflect.ownKeys(realWindow)])); },
    });
    return env;
}
const runners = [];
const contexts = new Map();
for (const item of greeting.list) {
    const config = item.config;
    let instance;
    try { instance = API(config, realWindow); } catch (e) { continue; }
    const env = makeEnv(instance.api, instance.firefox);
    const styles = makeStyles();
    const isolated = source => {
        const fn = compile('(function (__mimirEnv) { with (__mimirEnv) {\n' + source + '\n} })');
        return fn.call(env, env);
    };
    const runner = {
        config,
        instance,
        run(code, file, world) {
            const tail = file ? '\n//# sourceURL=mimir-ext://' + config.host + '/' + String(file).replace(/^\//, '') : '';
            try {
                if (world === 'MAIN') { return mainWorld(code + tail); }
                return isolated(code + tail);
            } catch (e) {
                console.error(e);
                return undefined;
            }
        },
        evaluate(code, file, world) {
            if (world === 'MAIN') { return mainWorld(code); }
            let fn = null;
            try { fn = compile('(function (__mimirEnv) { with (__mimirEnv) { return (\n' + code + '\n); } })'); } catch (e) { fn = null; }
            if (fn) { return fn.call(env, env); }
            return runner.run(code, file, world);
        },
        runFunc(func, args, world) {
            const list = Array.isArray(args) ? args : [];
            const code = '(' + func + ').apply(null, ' + stringify(list) + ')';
            return world === 'MAIN' ? mainWorld(code) : isolated('return ' + code + ';');
        },
        async exec(e) {
            let result = null;
            try {
                for (const piece of e.pieces || []) {
                    if (piece.func) {
                        result = await runner.runFunc(piece.func, piece.args, e.world);
                    } else {
                        result = await (piece.file ? runner.run(piece.code || '', piece.file, e.world) : runner.evaluate(piece.code || '', null, e.world));
                    }
                }
            } catch (x) {
                console.error(x);
                result = null;
            }
            let copy = null;
            try { copy = result === undefined ? null : parse(stringify(result)); } catch (x) { }
            instance.call('reply', e.id, { frameId: config.frameId || 0, result: copy }, true).catch(() => {});
        },
        css(e) {
            for (const c of e.add || []) { styles.add(c); }
            for (const c of e.remove || []) { styles.remove(c); }
        },
    };
    runners.push({ runner, scripts: item.scripts || [] });
    contexts.set(config.ctx, runner);
}
function runPhase(phase) {
    for (const { runner, scripts } of runners) {
        for (const script of scripts) {
            const at = script.runAt || 'document_idle';
            if (at !== phase) { continue; }
            const world = script.world || 'ISOLATED';
            const code = (script.js || []).map(piece => piece.code + '\n//# sourceURL=mimir-ext://' + runner.config.host + '/' + String(piece.file || '').replace(/^\//, '')).join('\n;\n');
            if (code) { runner.run(code, null, world); }
        }
    }
}
for (const { runner, scripts } of runners) {
    for (const script of scripts) {
        for (const c of script.css || []) { runner.css({ add: [c] }); }
    }
}
runPhase('document_start');
let ended = false;
let idled = false;
function end() {
    if (ended) { return; }
    ended = true;
    runPhase('document_end');
    realWindow.setTimeout(idle, 0);
}
function idle() {
    if (idled) { return; }
    if (!ended) { end(); }
    idled = true;
    runPhase('document_idle');
}
if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', end, { once: true });
    realWindow.addEventListener('load', idle, { once: true });
} else {
    end();
    if (document.readyState === 'complete') { idle(); } else { realWindow.addEventListener('load', idle, { once: true }); }
}
let live = true;
realWindow.addEventListener('pagehide', e => { if (!e.persisted) { live = false; } }, true);
const names = Array.from(contexts.keys()).join(',');
(async function pump() {
    while (live) {
        let list = null;
        try {
            const r = await realFetch(H + 'poll?ctx=' + encodeURIComponent(names));
            if (r.status === 410) { return; }
            list = await r.json();
        } catch (e) {
            await new Promise(ok => realWindow.setTimeout(ok, 1000));
            continue;
        }
        for (const group of list || []) {
            const runner = contexts.get(group.c);
            if (!runner) { continue; }
            for (const e of group.e || []) {
                try { runner.instance.handle(e, runner); } catch (x) { console.error(x); }
            }
        }
    }
})();
})();
