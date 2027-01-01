(() => {
  const handlers = new Set();
  const add = EventTarget.prototype.addEventListener;
  const remove = EventTarget.prototype.removeEventListener;
  EventTarget.prototype.addEventListener = function (type, listener, options) {
    if (this === window && type === "beforeunload" && listener) handlers.add(listener);
    return add.call(this, type, listener, options);
  };
  EventTarget.prototype.removeEventListener = function (type, listener, options) {
    if (this === window && type === "beforeunload") handlers.delete(listener);
    return remove.call(this, type, listener, options);
  };
  Object.defineProperty(window, "__easelCanRest", {
    value: () => {
      if (!navigator.onLine) return false;
      let blocked = false;
      const event = {
        type: "beforeunload",
        target: window,
        currentTarget: window,
        preventDefault() { blocked = true; },
        stopPropagation() {},
        stopImmediatePropagation() {},
        get returnValue() { return ""; },
        set returnValue(value) { if (value) blocked = true; },
      };
      for (const handler of [...handlers, window.onbeforeunload]) {
        if (!handler) continue;
        try {
          const result = typeof handler === "function" ? handler.call(window, event) : handler.handleEvent(event);
          if (typeof result === "string" && result) blocked = true;
        } catch {
          blocked = true;
        }
      }
      return !blocked;
    },
  });
})();
