    // DOM post-connection steps run after the whole insertion and its mutation records,
    // but before the inserting call returns. Reentrant insertions get their own steps.
    // https://html.spec.whatwg.org/multipage/scripting.html#script-processing-model
    let scriptMutationBatch = null;
    function withScriptMutationBatch(callback) {
        if (scriptMutationBatch) return callback();
        const pending = [];
        scriptMutationBatch = pending;
        try { return callback(); }
        finally {
            scriptMutationBatch = null;
            for (const step of pending) step();
        }
    }
    const isHtmlScript = node => {
        return nativeNodeType(node) === 1 && nativeNodeNamespace(node) === htmlNamespace &&
            nativeNodeLocalName(node) === 'script';
    };
    // The text that each script made by script last got through a checked setter. A change by any
    // other way, such as appending a text node, has to pass the check before the script runs.
    // Scripts from the parser have no entry until something changes their children.
    // https://w3c.github.io/trusted-types/dist/spec/#prepare-script-text
    const scriptTexts = new WeakMap();
    const rememberCreatedScript = (element, name) => {
        if (name.length >= 6 && isHtmlScript(element)) scriptTexts.set(element, '');
    };
    const rememberClonedScripts = (source, clone) => {
        if (!host('trustedTypesRequired')) {
            if (scriptTexts.has(source)) scriptTexts.set(clone, scriptTexts.get(source));
            return;
        }
        const originals = inclusiveElementDescendants(source).filter(isHtmlScript);
        const copies = inclusiveElementDescendants(clone).filter(isHtmlScript);
        copies.forEach((copy, index) => {
            if (scriptTexts.has(originals[index])) scriptTexts.set(copy, scriptTexts.get(originals[index]));
        });
    };
    function hasTrustedText(script) {
        if (!scriptTexts.has(script) || !script.isConnected || script.hasAttribute('src') ||
            !host('trustedTypesRequired')) return true;
        const text = script.textContent;
        if (!text || text === scriptTexts.get(script)) return true;
        let trusted;
        try { trusted = String(trustedText('TrustedScript', text, 'HTMLScriptElement text')); }
        catch (_) { return false; }
        scriptTexts.set(script, trusted);
        if (trusted === text) return true;
        // Replacing the text prepares the script again, now with text that is trusted.
        applyNative(nativeTextSetter, script, [trusted]);
        return false;
    }
    function prepareInsertedScript(node) {
        if (!isHtmlScript(node) || !hasTrustedText(node)) return;
        const prepared = host('prepareInsertedScript', nodeId(node));
        if (!prepared) return;
        scriptTexts.delete(node);
        const previous = document._currentScript;
        const root = host('rootNode', nodeId(node), false);
        document._currentScript = root && host('shadowHost', root) ? null : node;
        host('parserScriptEnter', nodeId(document));
        try {
            runPreparedInlineScript(node, prepared);
        } catch (error) {
            reportGlobalException(error, 'inline script', windowObject, prepared.url);
        } finally {
            host('parserScriptLeave', nodeId(document));
            document._currentScript = previous;
        }
    }
    function runPreparedInlineScript(node, prepared) {
        const result = host('runParserScript', prepared.code, prepared.url, nodeId(node));
        if (result === true) {
            host('parserWriteExecuted');
        } else if (typeof result === 'string') {
            const report = JSON.parse(result);
            for (const violation of report.violations) {
                queuePolicyViolation(node, {
                    documentURI: report.documentUrl,
                    blockedURI: 'inline',
                    effectiveDirective: 'script-src-elem',
                    violatedDirective: 'script-src-elem',
                    originalPolicy: violation.originalPolicy,
                    sourceFile: report.documentUrl,
                    sample: violation.sample,
                    disposition: 'enforce',
                });
            }
        }
    }
    function scriptChildrenChanged(parent) {
        if (!isHtmlScript(parent)) return;
        if (!scriptTexts.has(parent)) scriptTexts.set(parent, '');
        if (scriptMutationBatch) scriptMutationBatch.push(() => prepareInsertedScript(parent));
        else prepareInsertedScript(parent);
    }
    function insertedScriptSteps(parent, roots) {
        const scripts = [];
        for (const root of roots) {
            // Snapshot before any script executes: removed later siblings are then checked
            // for connectivity at preparation, and newly inserted nodes run their own steps.
            for (const node of inclusiveElementDescendants(root))
                if (isHtmlScript(node)) scripts.push(node);
        }
        const run = () => {
            for (const script of scripts) prepareInsertedScript(script);
            // DOM insertion finishes descendant post-connection steps before the
            // parent's children-changed steps (including a script parent).
            prepareInsertedScript(parent);
        };
        if (scriptMutationBatch) scriptMutationBatch.push(run);
        else run();
    }
