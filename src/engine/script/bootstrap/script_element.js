    // HTML's force-async state is not the reflected async content attribute.
    // https://html.spec.whatwg.org/multipage/scripting.html#dom-script-async
    const nativeTextSetter = Object.getOwnPropertyDescriptor(Node.prototype, 'textContent').set;
    const setScriptText = (script, value, property) => {
        const text = String(trustedText('TrustedScript', value, 'HTMLScriptElement ' + property));
        if (scriptTexts.has(script)) scriptTexts.set(script, text);
        applyNative(nativeTextSetter, script, [text]);
    };
    class HTMLScriptElement extends HTMLElement {
        get async() { return host('scriptForceAsync', nodeId(this)) || this.hasAttribute('async'); }
        set async(value) {
            host('scriptClearForceAsync', nodeId(this));
            this.toggleAttribute('async', !!value);
        }
        get defer() { return this.hasAttribute('defer'); }
        set defer(value) { this.toggleAttribute('defer', !!value); }
        get noModule() { return this.hasAttribute('nomodule'); }
        set noModule(value) { this.toggleAttribute('nomodule', !!value); }
        get integrity() { return this.getAttribute('integrity') || ''; }
        set integrity(value) { this.setAttribute('integrity', String(value)); }
        get crossOrigin() { return this.getAttribute('crossorigin'); }
        set crossOrigin(value) {
            if (value == null) this.removeAttribute('crossorigin');
            else this.setAttribute('crossorigin', String(value));
        }
        get referrerPolicy() { return this.getAttribute('referrerpolicy') || ''; }
        set referrerPolicy(value) { this.setAttribute('referrerpolicy', String(value)); }
        get text() { return this.textContent; }
        set text(value) { setScriptText(this, value, 'text'); }
        get textContent() { return super.textContent; }
        set textContent(value) { setScriptText(this, value ?? '', 'textContent'); }
        get innerText() { return super.innerText; }
        set innerText(value) { setScriptText(this, value ?? '', 'innerText'); }
    }
