    windowObject.URL.createObjectURL = value => createObjectUrl(value);
    windowObject.URL.revokeObjectURL = value => revokeObjectUrl(value);
    // The text of a blob: script, read when its Worker is constructed: the page may revoke the
    // URL right afterwards. Null for other URLs and for revoked ones.
    globalThis.__objectUrlScript = url => {
        const bytes = readImageBitmapBlob(objectUrlValue(String(url).split('#', 1)[0]));
        return bytes ? new TextDecoder().decode(bytes) : null;
    };
