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
