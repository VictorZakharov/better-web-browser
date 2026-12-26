# Web Authentication

Secure top-level documents can create and use passkeys and security keys through
`navigator.credentials.create({publicKey})` and `get({publicKey})`, following
[Web Authentication Level 3](https://www.w3.org/TR/webauthn-3/). Private keys never enter Breeze:
Windows shows its own prompt and Windows Hello, a phone or a security key signs.

## Who decides what

The renderer checks and converts the page's options, then sends a bounded request. The browser
process does everything that a site is trusted for:

- It takes the origin from its own record of the document and refuses embedded documents.
- It checks the relying party ID: the page's own host, or a parent domain that is not a public
  suffix. IP addresses are refused. `localhost` works over HTTP for development.
- It writes the client data that the authenticator signs, in the byte form the specification fixes.
- It opens a prompt only over a visible window in front, showing that tab. A document's first
  prompt needs no click, for pages that ask on load. Every later one needs a user action, so a page
  cannot answer each dismissal with another prompt.

Aborting a request, leaving the page and closing the tab or window all dismiss the prompt. A
dismissed prompt, a timeout and a refusal all report `NotAllowedError`, so a page cannot tell which
accounts exist.

`webauthn.dll` is loaded by the first request, not at start-up. Windows 10 before version 1903 does
not have it; requests there report `NotSupportedError`.

## Not implemented

- Sign-in suggestions in form autofill. `isConditionalMediationAvailable()` returns false.
- Extensions other than `credProps`, related origins, and enterprise attestation.
- Stored passwords: `PasswordCredential` is absent, and `store()` reports `NotSupportedError`.
- Delegation to embedded documents through Permissions Policy.

## Checks

Automated tests cover the option conversion, replies, cancellation, relying party rules, client data
bytes, message bounds, and that Windows provides every function. They never open the prompt, so
creating and using a real passkey is a manual check, for example on a WebAuthn demonstration site.
