// navigator.credentials with public-key credentials (passkeys and security keys). The browser
// shows Windows' own prompt; this realm only describes the request and receives the answer.
// https://www.w3.org/TR/credential-management-1/ and https://www.w3.org/TR/webauthn-3/
(() => {
    'use strict';
    const native = globalThis.__hostCall;
    const context = native('credentialContext');
    if (context === 'none') {
        // Every realm's embedder captures this hook, also where the interface is absent.
        globalThis.__receiveCredentialUpdate = () => {};
        return;
    }
    const {copyBytes, fromBase64, receive, toBase64} = globalThis.__credentialTypes;
    delete globalThis.__credentialTypes;
    const internal = Symbol('CredentialsContainer'), pending = new Map();
    const DEFAULT_TIMEOUT = 300_000, MIN_TIMEOUT = 30_000, MAX_TIMEOUT = 600_000;
    const fail = (message, name) => { throw new DOMException(message, name); };
    const send = action => Number(native('credentialRequest', JSON.stringify(action)));

    const dictionary = (value, name) => {
        if (value === undefined || value === null) return {};
        if (typeof value !== 'object' && typeof value !== 'function')
            throw new TypeError(`${name} must be a dictionary`);
        return value;
    };
    const required = (object, member, owner) => {
        const value = object[member];
        if (value === undefined) throw new TypeError(`${owner} requires ${member}`);
        return value;
    };
    const bytes = (value, name) => toBase64(copyBytes(value, name));
    // An unknown value of an enumeration counts as absent, so that new values do not break pages.
    const choice = (value, allowed, fallback) => {
        value = value === undefined ? fallback : String(value);
        return allowed.includes(value) ? value : fallback;
    };
    const verification = value => choice(value, ['required', 'preferred', 'discouraged'], 'preferred');
    const timeout = value => {
        value = value === undefined ? DEFAULT_TIMEOUT : Number(value);
        return Number.isFinite(value)
            ? Math.trunc(Math.min(Math.max(value, MIN_TIMEOUT), MAX_TIMEOUT)) : DEFAULT_TIMEOUT;
    };
    const descriptors = (list, name) => {
        if (list === undefined) return [];
        const all = [...list], known = [];
        for (const entry of all) {
            const type = String(required(dictionary(entry, name), 'type', name));
            const id = bytes(required(entry, 'id', name), `${name} id`);
            const transports = entry.transports === undefined ? [] : [...entry.transports].map(String);
            if (type === 'public-key') known.push({id, transports});
        }
        if (all.length && !known.length) fail(`${name} has no public-key credential`, 'NotAllowedError');
        return known;
    };

    const creation = options => {
        const name = 'PublicKeyCredentialCreationOptions';
        const rp = dictionary(required(options, 'rp', name), 'rp');
        const user = dictionary(required(options, 'user', name), 'user');
        const parameters = [...required(options, 'pubKeyCredParams', name)].map(entry => ({
            type: String(required(dictionary(entry, 'pubKeyCredParams'), 'type', 'pubKeyCredParams')),
            algorithm: Number(required(entry, 'alg', 'pubKeyCredParams')) | 0
        }));
        const algorithms = parameters.filter(entry => entry.type === 'public-key')
            .map(entry => entry.algorithm);
        if (parameters.length && !algorithms.length)
            fail('No public-key algorithm was requested', 'NotSupportedError');
        const userId = copyBytes(required(user, 'id', 'user'), 'user.id');
        if (userId.length < 1 || userId.length > 64)
            throw new TypeError('user.id must have between 1 and 64 bytes');
        const selection = dictionary(options.authenticatorSelection, 'authenticatorSelection');
        return {
            challenge: bytes(required(options, 'challenge', name), 'challenge'),
            rpId: rp.id === undefined ? null : String(rp.id),
            rpName: String(required(rp, 'name', 'rp')),
            userId: toBase64(userId),
            userName: String(required(user, 'name', 'user')),
            userDisplayName: String(required(user, 'displayName', 'user')),
            algorithms: algorithms.length ? algorithms : [-7, -257],
            exclude: descriptors(options.excludeCredentials, 'excludeCredentials'),
            attachment: choice(selection.authenticatorAttachment, ['platform', 'cross-platform'], 'any'),
            residentKey: choice(selection.residentKey, ['required', 'preferred', 'discouraged'],
                selection.requireResidentKey ? 'required' : 'discouraged'),
            userVerification: verification(selection.userVerification),
            attestation: choice(options.attestation, ['none', 'indirect', 'direct'], 'none'),
            timeoutMillis: timeout(options.timeout)
        };
    };
    const assertion = options => ({
        challenge: bytes(required(options, 'challenge', 'PublicKeyCredentialRequestOptions'), 'challenge'),
        rpId: options.rpId === undefined ? null : String(options.rpId),
        allow: descriptors(options.allowCredentials, 'allowCredentials'),
        userVerification: verification(options.userVerification),
        timeoutMillis: timeout(options.timeout)
    });

    const request = (action, signal, extensions) => new Promise((resolve, reject) => {
        const id = send(action);
        const abort = () => {
            if (!pending.delete(id)) return;
            send({kind: 'cancel', options: {target: id}});
            reject(signal.reason);
        };
        pending.set(id, {
            resolve, reject, extensions,
            settled: () => signal?.removeEventListener('abort', abort)
        });
        signal?.addEventListener('abort', abort, {once: true});
    });
    const start = async (kind, options, convert) => {
        options = dictionary(options, 'options');
        const signal = options.signal;
        if (signal !== undefined && !(signal instanceof AbortSignal))
            throw new TypeError('signal must be an AbortSignal');
        if (options.publicKey === undefined)
            fail('Only public-key credentials are supported', 'NotSupportedError');
        const mediation = options.mediation === undefined ? 'optional' : String(options.mediation);
        if (!['silent', 'optional', 'conditional', 'required'].includes(mediation))
            throw new TypeError(`Unknown mediation requirement ${mediation}`);
        if (mediation === 'conditional')
            throw new TypeError('Conditional mediation is not supported');
        if (signal?.aborted) throw signal.reason;
        // A public-key credential always involves its user.
        if (mediation === 'silent') return null;
        if (context === 'frame') fail('Credentials are not available to embedded documents', 'NotAllowedError');
        const publicKey = dictionary(options.publicKey, 'publicKey');
        const converted = convert(publicKey);
        const extensions = dictionary(publicKey.extensions, 'extensions');
        return request({kind, options: converted}, signal, {credProps: !!extensions.credProps});
    };

    class CredentialsContainer {
        constructor(key) {
            if (key !== internal) throw new TypeError('Illegal constructor');
        }
        async create(options) { return start('create', options, creation); }
        async get(options) { return start('get', options, assertion); }
        async store(credential) {
            if (!(credential instanceof Credential)) throw new TypeError('store requires a Credential');
            fail('Public-key credentials are stored when they are created', 'NotSupportedError');
        }
        // No credential is ever handed over without asking, so there is nothing to turn off.
        async preventSilentAccess() {}
    }
    Object.defineProperty(CredentialsContainer.prototype, Symbol.toStringTag,
        {value: 'CredentialsContainer', configurable: true});
    const container = new CredentialsContainer(internal);
    Object.defineProperty(globalThis, 'CredentialsContainer',
        {value: CredentialsContainer, writable: true, configurable: true});
    Object.defineProperty(navigator, 'credentials',
        {configurable: true, enumerable: true, get: () => container});

    const platformVerifier = async () => context === 'frame' ? false
        : (await request({kind: 'platformVerifierAvailable'})).available;
    const parseDescriptors = list => list?.map(entry => ({...entry, id: fromBase64(entry.id)}));
    const parsed = object => Object.fromEntries(
        Object.entries(object).filter(([, value]) => value !== undefined));
    const statics = {
        isUserVerifyingPlatformAuthenticatorAvailable: () => platformVerifier(),
        isConditionalMediationAvailable: async () => false,
        async getClientCapabilities() {
            const available = await platformVerifier();
            return {
                conditionalCreate: false, conditionalGet: false,
                passkeyPlatformAuthenticator: available, relatedOrigins: false,
                signalAllAcceptedCredentials: false, signalCurrentUserDetails: false,
                signalUnknownCredential: false, userVerifyingPlatformAuthenticator: available
            };
        },
        parseCreationOptionsFromJSON(options) {
            const user = dictionary(required(options, 'user', 'options'), 'user');
            return parsed({
                ...options,
                challenge: fromBase64(required(options, 'challenge', 'options')),
                user: {...user, id: fromBase64(required(user, 'id', 'user'))},
                excludeCredentials: parseDescriptors(options.excludeCredentials)
            });
        },
        parseRequestOptionsFromJSON(options) {
            return parsed({
                ...options,
                challenge: fromBase64(required(options, 'challenge', 'options')),
                allowCredentials: parseDescriptors(options.allowCredentials)
            });
        }
    };
    for (const [name, value] of Object.entries(statics))
        Object.defineProperty(PublicKeyCredential, name,
            {value, writable: true, enumerable: true, configurable: true});

    globalThis.__receiveCredentialUpdate = payload => {
        const update = JSON.parse(String(payload)), id = Number(update.id);
        const item = pending.get(id);
        if (!item) return;
        pending.delete(id);
        item.settled();
        if (update.error) return item.reject(new DOMException(update.message, update.error));
        const value = update.value;
        if (value.kind === 'platformVerifier') return item.resolve(value);
        const extensions = {};
        if (value.kind === 'created' && item.extensions.credProps)
            extensions.credProps = value.discoverable == null ? {} : {rk: value.discoverable};
        item.resolve(receive(value, extensions));
    };
})();
