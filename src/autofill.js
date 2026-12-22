// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

(function () {
'use strict';
if (!/^https?:$/.test(location.protocol)) {
    return;
}
const W = window;
const XHR = W.XMLHttpRequest;
const realFetch = W.fetch.bind(W);
const stringify = JSON.stringify;
const parse = JSON.parse;
const H = 'mimir-ext://host/__mimir/';
function hello() {
    try {
        const x = new XHR();
        x.open('GET', H + 'call?d=' + encodeURIComponent(stringify({ ctx: '', m: 'autofill.hello', a: { url: location.href } })), false);
        x.send();
        return parse(x.responseText);
    } catch (e) {
        return null;
    }
}
const greeting = hello();
if (!greeting || !greeting.ok) {
    return;
}
const token = greeting.token;
function call(m, a) {
    return realFetch(H + 'call?d=' + encodeURIComponent(stringify({ ctx: '', m, a: Object.assign({ token }, a || {}) })))
        .then(r => r.json())
        .catch(() => null);
}
const valueSetter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
const textTypes = ['text', 'email', 'tel', 'username', ''];
function visible(el) {
    const r = el.getBoundingClientRect();
    if (r.width <= 0 || r.height <= 0) {
        return false;
    }
    const style = W.getComputedStyle(el);
    return style.visibility !== 'hidden' && style.display !== 'none';
}
function passwordFields(scope) {
    return Array.from((scope || document).querySelectorAll('input[type=password]')).filter(el => !el.disabled && visible(el));
}
function usernameFor(pw) {
    const scope = pw.form || document;
    const marked = scope.querySelector('input[autocomplete~=username]');
    if (marked && visible(marked)) {
        return marked;
    }
    const inputs = Array.from(scope.querySelectorAll('input')).filter(el => !el.disabled && visible(el));
    const at = inputs.indexOf(pw);
    for (let i = at - 1; i >= 0; i--) {
        const type = (inputs[i].getAttribute('type') || 'text').toLowerCase();
        if (textTypes.includes(type)) {
            return inputs[i];
        }
        if (type === 'password') {
            break;
        }
    }
    return null;
}
function loginField(el) {
    if (!(el instanceof HTMLInputElement)) {
        return null;
    }
    const type = (el.getAttribute('type') || 'text').toLowerCase();
    if (type === 'password') {
        return { pw: el, user: usernameFor(el), kind: 'pass' };
    }
    if (textTypes.includes(type)) {
        const pw = passwordFields(el.form || document).find(p => !el.form || p.form === el.form);
        if (pw && usernameFor(pw) === el) {
            return { pw, user: el, kind: 'user' };
        }
        if (!pw && (el.getAttribute('autocomplete') || '').includes('username')) {
            return { pw: null, user: el, kind: 'user' };
        }
    }
    return null;
}
function setValue(el, value) {
    if (!el) {
        return;
    }
    el.focus();
    valueSetter.call(el, value);
    el.dispatchEvent(new Event('input', { bubbles: true }));
    el.dispatchEvent(new Event('change', { bubbles: true }));
}
let current = null;
let filling = false;
function report(target) {
    if (filling) {
        return;
    }
    const field = loginField(target);
    if (!field) {
        if (current) {
            current = null;
            call('autofill.blur');
        }
        return;
    }
    current = field;
    const r = target.getBoundingClientRect();
    call('autofill.focus', { rect: { x: r.left, y: r.top, w: r.width, h: r.height }, top: W === W.top, dpr: W.devicePixelRatio || 1, kind: field.kind });
}
document.addEventListener('focusin', e => { if (e.isTrusted) { report(e.target); } }, true);
document.addEventListener('mousedown', e => {
    if (e.isTrusted && e.target === document.activeElement) {
        report(e.target);
    }
}, true);
document.addEventListener('focusout', e => {
    if (!e.isTrusted || !current) {
        return;
    }
    W.setTimeout(() => {
        if (!loginField(document.activeElement)) {
            current = null;
            call('autofill.blur');
        }
    }, 200);
}, true);
document.addEventListener('keydown', e => {
    if (e.isTrusted && e.key === 'Escape' && current) {
        call('autofill.blur');
    }
}, true);
W.addEventListener('scroll', () => { if (current) { call('autofill.blur'); } }, true);
let lastSent = 0;
function capture(scope) {
    const pw = passwordFields(scope).find(p => p.value);
    if (!pw) {
        return;
    }
    const now = Date.now();
    if (now - lastSent < 1500) {
        return;
    }
    lastSent = now;
    const user = usernameFor(pw);
    call('autofill.submitted', { username: user ? user.value : '', password: pw.value });
}
document.addEventListener('submit', e => { if (e.isTrusted) { capture(e.target); } }, true);
document.addEventListener('click', e => {
    if (!e.isTrusted || !e.target || !e.target.closest) {
        return;
    }
    const button = e.target.closest('button,input[type=submit],input[type=button],input[type=image],[role=button]');
    if (!button) {
        return;
    }
    const scope = button.form || button.closest('form') || document;
    if (passwordFields(scope).some(p => p.value)) {
        capture(scope);
    }
}, true);
document.addEventListener('keydown', e => {
    if (e.isTrusted && e.key === 'Enter' && e.target instanceof HTMLInputElement && loginField(e.target)) {
        capture(e.target.form || document);
    }
}, true);
function fill(event) {
    let field = loginField(document.activeElement) || current;
    if (!field) {
        const pw = passwordFields(document)[0];
        if (pw) {
            field = { pw, user: usernameFor(pw) };
        }
    }
    if (!field) {
        return;
    }
    filling = true;
    try {
        if (field.user && event.username) {
            setValue(field.user, event.username);
        }
        if (field.pw) {
            setValue(field.pw, event.password);
        }
    } finally {
        filling = false;
    }
    call('autofill.blur');
}
let polling = false;
async function poll() {
    for (;;) {
        const r = await call('autofill.wait');
        if (!r) {
            await new Promise(ok => W.setTimeout(ok, 1000));
            continue;
        }
        if (r.gone) {
            return;
        }
        for (const event of r.r || []) {
            if (event.t === 'fill') {
                W.setTimeout(() => fill(event), 0);
            }
        }
    }
}
let scanQueued = false;
function scan() {
    scanQueued = false;
    if (polling) {
        return;
    }
    if (passwordFields(document).length || document.querySelector('input[autocomplete~=username]')) {
        polling = true;
        poll();
    }
}
function queueScan() {
    if (!scanQueued && !polling) {
        scanQueued = true;
        W.setTimeout(scan, 400);
    }
}
if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', scan, { once: true });
} else {
    scan();
}
new MutationObserver(queueScan).observe(document, { childList: true, subtree: true });
})();
