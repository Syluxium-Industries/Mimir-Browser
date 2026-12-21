(function () {
    try {
        if (typeof window.requestIdleCallback !== "function") {
            var idleHandles = new Map();
            var idleNext = 1;
            window.requestIdleCallback = function (callback, options) {
                var handle = idleNext++;
                var start = Date.now();
                var timer = setTimeout(function () {
                    idleHandles.delete(handle);
                    callback({ didTimeout: false, timeRemaining: function () { return Math.max(0, 50 - (Date.now() - start)); } });
                }, 1);
                idleHandles.set(handle, timer);
                return handle;
            };
            window.cancelIdleCallback = function (handle) {
                clearTimeout(idleHandles.get(handle));
                idleHandles.delete(handle);
            };
        }
    } catch (error) {
    }
    try {
        if (typeof HTMLDocument === "function" && document instanceof HTMLDocument === false) {
            var baseInstance = Function.prototype[Symbol.hasInstance];
            Object.defineProperty(HTMLDocument, Symbol.hasInstance, {
                value: function (o) { return baseInstance.call(HTMLDocument, o) || (o instanceof Document && o.contentType === "text/html"); },
                configurable: true,
            });
        }
    } catch (error) {
    }
    if (window.__mimirState) {
        return;
    }
    var state = { errors: 0, messages: [] };
    try {
        Object.defineProperty(window, "__mimirState", { value: state, enumerable: false });
    } catch (error) {
        return;
    }
    var note = function (text) {
        state.errors++;
        if (state.messages.length < 40) {
            state.messages.push(String(text).slice(0, 200));
        }
    };
    window.addEventListener("error", function (event) {
        if (event.target && event.target !== window && !event.message) {
            return;
        }
        note(event.message || (event.error && event.error.message) || "error");
    }, true);
    window.addEventListener("unhandledrejection", function (event) {
        var reason = event.reason;
        note((reason && (reason.message || String(reason))) || "rejection");
    });
})();
(function () {
    if (typeof Element === "undefined" || typeof Element.prototype.animate === "function") {
        return;
    }
    var finalFrame = function (keyframes) {
        if (Array.isArray(keyframes)) {
            return keyframes.length ? keyframes[keyframes.length - 1] || {} : {};
        }
        var frame = {};
        if (keyframes && typeof keyframes === "object") {
            for (var name in keyframes) {
                var value = keyframes[name];
                frame[name] = Array.isArray(value) ? value[value.length - 1] : value;
            }
        }
        return frame;
    };
    Element.prototype.animate = function (keyframes, options) {
        var element = this;
        var end = finalFrame(keyframes);
        var fill = options && typeof options === "object" ? options.fill : undefined;
        var styles = {};
        for (var name in end) {
            if (name !== "offset" && name !== "easing" && name !== "composite") {
                styles[name] = end[name];
            }
        }
        var apply = function () {
            for (var property in styles) {
                try {
                    element.style[property] = styles[property];
                } catch (error) {}
            }
        };
        if (fill === "forwards" || fill === "both") {
            apply();
        }
        var listeners = [];
        var animation = {
            id: "",
            playState: "finished",
            pending: false,
            currentTime: null,
            startTime: null,
            playbackRate: 1,
            effect: null,
            timeline: null,
            onfinish: null,
            oncancel: null,
            onremove: null,
            play: function () {},
            pause: function () {},
            reverse: function () {},
            cancel: function () {},
            finish: function () {},
            persist: function () {},
            updatePlaybackRate: function () {},
            commitStyles: apply,
            addEventListener: function (type, listener) {
                if (type === "finish" && typeof listener === "function") {
                    listeners.push(listener);
                }
            },
            removeEventListener: function (type, listener) {
                listeners = listeners.filter(function (item) {
                    return item !== listener;
                });
            },
            dispatchEvent: function () {
                return true;
            }
        };
        animation.ready = Promise.resolve(animation);
        animation.finished = Promise.resolve(animation);
        setTimeout(function () {
            var event = { type: "finish", target: animation, currentTime: null, timelineTime: null };
            if (typeof animation.onfinish === "function") {
                try {
                    animation.onfinish(event);
                } catch (error) {}
            }
            listeners.forEach(function (listener) {
                try {
                    listener.call(animation, event);
                } catch (error) {}
            });
        }, 0);
        return animation;
    };
    if (typeof Element.prototype.getAnimations !== "function") {
        Element.prototype.getAnimations = function () {
            return [];
        };
    }
    if (typeof Document !== "undefined" && typeof Document.prototype.getAnimations !== "function") {
        Document.prototype.getAnimations = function () {
            return [];
        };
    }
})();
(function () {
    if (typeof window.IntersectionObserver === "function") {
        return;
    }
    var observers = [];
    var scheduled = false;
    var viewport = function (root) {
        if (root && root.getBoundingClientRect) {
            return root.getBoundingClientRect();
        }
        var width = window.innerWidth || document.documentElement.clientWidth;
        var height = window.innerHeight || document.documentElement.clientHeight;
        return { top: 0, left: 0, right: width, bottom: height, width: width, height: height, x: 0, y: 0 };
    };
    var margin = function (text) {
        var parts = String(text || "0px").trim().split(/\s+/).map(function (part) { return parseFloat(part) || 0; });
        while (parts.length < 4) {
            parts.push(parts[parts.length === 3 ? 1 : 0]);
        }
        return parts;
    };
    var check = function () {
        scheduled = false;
        observers.forEach(function (observer) {
            var root = viewport(observer.root);
            var m = observer._margin;
            var bounds = { top: root.top - m[0], right: root.right + m[1], bottom: root.bottom + m[2], left: root.left - m[3] };
            var entries = [];
            observer._targets.forEach(function (record) {
                var rect = record.target.getBoundingClientRect();
                var top = Math.max(rect.top, bounds.top);
                var bottom = Math.min(rect.bottom, bounds.bottom);
                var left = Math.max(rect.left, bounds.left);
                var right = Math.min(rect.right, bounds.right);
                var width = Math.max(0, right - left);
                var height = Math.max(0, bottom - top);
                var area = rect.width * rect.height;
                var ratio = area > 0 ? (width * height) / area : (width >= 0 && height >= 0 && rect.bottom >= bounds.top && rect.top <= bounds.bottom ? 1 : 0);
                var visible = rect.bottom >= bounds.top && rect.top <= bounds.bottom && rect.right >= bounds.left && rect.left <= bounds.right;
                var level = observer.thresholds.filter(function (threshold) { return ratio >= threshold; }).length;
                if (record.visible !== visible || record.level !== level) {
                    record.visible = visible;
                    record.level = level;
                    entries.push({
                        target: record.target,
                        isIntersecting: visible,
                        intersectionRatio: visible ? ratio : 0,
                        boundingClientRect: rect,
                        intersectionRect: { top: top, left: left, bottom: bottom, right: right, width: width, height: height, x: left, y: top },
                        rootBounds: root,
                        time: Date.now()
                    });
                }
            });
            if (entries.length) {
                try {
                    observer._callback.call(observer, entries, observer);
                } catch (error) {
                    setTimeout(function () { throw error; });
                }
            }
        });
    };
    var schedule = function () {
        if (!scheduled) {
            scheduled = true;
            (window.requestAnimationFrame || setTimeout)(check, 16);
        }
    };
    window.addEventListener("scroll", schedule, true);
    window.addEventListener("resize", schedule);
    setInterval(schedule, 400);
    var IntersectionObserver = function (callback, options) {
        options = options || {};
        this._callback = callback;
        this._targets = [];
        this._margin = margin(options.rootMargin);
        this.root = options.root || null;
        this.rootMargin = options.rootMargin || "0px";
        var threshold = options.threshold === undefined ? [0] : options.threshold;
        this.thresholds = (Array.isArray(threshold) ? threshold : [threshold]).slice().sort();
    };
    IntersectionObserver.prototype.observe = function (target) {
        if (!target || this._targets.some(function (record) { return record.target === target; })) {
            return;
        }
        this._targets.push({ target: target, visible: null, level: -1 });
        if (observers.indexOf(this) < 0) {
            observers.push(this);
        }
        schedule();
    };
    IntersectionObserver.prototype.unobserve = function (target) {
        this._targets = this._targets.filter(function (record) { return record.target !== target; });
    };
    IntersectionObserver.prototype.disconnect = function () {
        this._targets = [];
        var index = observers.indexOf(this);
        if (index >= 0) {
            observers.splice(index, 1);
        }
    };
    IntersectionObserver.prototype.takeRecords = function () {
        return [];
    };
    window.IntersectionObserver = IntersectionObserver;
    window.IntersectionObserverEntry = function () {};
})();
