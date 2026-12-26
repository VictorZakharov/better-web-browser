// The objects that Web Authentication hands to a page.
// https://www.w3.org/TR/webauthn-3/#iface-pkcredential
(() => {
    'use strict';
    if (globalThis.__hostCall('credentialContext') === 'none') return;
    const internal = Symbol('Credential'), slots = new WeakMap();
    const encode = globalThis.btoa, decode = globalThis.atob;
    const bufferLength = Object.getOwnPropertyDescriptor(ArrayBuffer.prototype, 'byteLength').get;

    const toBase64 = bytes => {
        let text = '';
        for (const byte of bytes) text += String.fromCharCode(byte);
        return encode(text).replaceAll('+', '-').replaceAll('/', '_').replace(/=+$/, '');
    };
    const fromBase64 = text => {
        text = String(text);
        if (/[^A-Za-z0-9_-]/.test(text)) throw new DOMException('Invalid base64url text', 'EncodingError');
        const binary = decode(text.replaceAll('-', '+').replaceAll('_', '/'));
        return Uint8Array.from(binary, character => character.charCodeAt(0)).buffer;
    };
    // The bytes of a BufferSource, copied before anything else can change them.
    const copyBytes = (source, name) => {
        if (ArrayBuffer.isView(source))
            return new Uint8Array(source.buffer, source.byteOffset, source.byteLength).slice();
        try { bufferLength.call(source); } catch (_) { throw new TypeError(`${name} must be a BufferSource`); }
        return new Uint8Array(source).slice();
    };
    const slot = object => {
        const data = slots.get(object);
        if (!data) throw new TypeError('Illegal invocation');
        return data;
    };
    const base = Parent => class extends Parent {
        constructor(key, data) {
            if (key !== internal) throw new TypeError('Illegal constructor');
            super(key, data);
            slots.set(this, data);
        }
    };
    const Root = base(class {});
    const defined = object => Object.fromEntries(
        Object.entries(object).filter(([, value]) => value !== undefined && value !== null));

    class Credential extends Root {
        get id() { return slot(this).id; }
        get type() { return 'public-key'; }
    }
    class AuthenticatorResponse extends Root {
        get clientDataJSON() { return slot(this).clientData; }
    }
    class AuthenticatorAttestationResponse extends AuthenticatorResponse {
        get attestationObject() { return slot(this).attestationObject; }
        getAuthenticatorData() { return slot(this).authenticatorData; }
        getPublicKey() { return slot(this).publicKey; }
        getPublicKeyAlgorithm() { return slot(this).algorithm; }
        getTransports() { return [...slot(this).transports]; }
    }
    class AuthenticatorAssertionResponse extends AuthenticatorResponse {
        get authenticatorData() { return slot(this).authenticatorData; }
        get signature() { return slot(this).signature; }
        get userHandle() { return slot(this).userHandle; }
    }
    class PublicKeyCredential extends Credential {
        get rawId() { return slot(this).rawId; }
        get response() { return slot(this).response; }
        get authenticatorAttachment() { return slot(this).attachment; }
        getClientExtensionResults() { return structuredClone(slot(this).extensions); }
        toJSON() {
            const {id, attachment, extensions, json} = slot(this);
            return defined({
                id, rawId: id, response: {...json}, authenticatorAttachment: attachment,
                clientExtensionResults: structuredClone(extensions), type: 'public-key'
            });
        }
    }
    for (const Interface of [Credential, PublicKeyCredential, AuthenticatorResponse,
        AuthenticatorAttestationResponse, AuthenticatorAssertionResponse]) {
        Object.defineProperty(Interface.prototype, Symbol.toStringTag,
            {value: Interface.name, configurable: true});
        Object.defineProperty(globalThis, Interface.name,
            {value: Interface, writable: true, configurable: true});
    }

    // Builds the credential from the browser's reply, whose binary fields are base64url text.
    const receive = (value, extensions) => {
        const created = value.kind === 'created';
        const buffer = text => text == null ? null : fromBase64(text);
        const response = {
            clientData: buffer(value.clientData),
            authenticatorData: buffer(value.authenticatorData),
            attestationObject: buffer(value.attestationObject),
            publicKey: buffer(value.publicKey),
            algorithm: value.algorithm ?? 0,
            transports: value.transports ?? [],
            signature: buffer(value.signature),
            userHandle: buffer(value.userHandle)
        };
        const Response = created ? AuthenticatorAttestationResponse : AuthenticatorAssertionResponse;
        return new PublicKeyCredential(internal, {
            id: value.id,
            rawId: buffer(value.id),
            response: new Response(internal, response),
            attachment: value.attachment ?? null,
            extensions,
            json: defined({
                clientDataJSON: value.clientData,
                authenticatorData: value.authenticatorData,
                attestationObject: value.attestationObject,
                transports: value.transports,
                publicKey: value.publicKey,
                publicKeyAlgorithm: created ? response.algorithm : undefined,
                signature: value.signature,
                userHandle: value.userHandle
            })
        });
    };
    globalThis.__credentialTypes = {copyBytes, fromBase64, receive, toBase64};
})();
