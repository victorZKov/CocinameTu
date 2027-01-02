# Security Policy (`SECURITY.md`)

> English translation of [`SECURITY.md`](./SECURITY.md). If they differ, the Spanish version applies.

In **CocinameTu**, family privacy and end-to-end encryption (*Local-First & Zero-Cloud-AI*) are essential parts of the project. We welcome any responsible audit of our cryptographic crates (`crates/crypto`, `crates/wasm-web`), the blind server (`crates/relay-server`) or the client applications (`apps/tauri-app`, `apps/web-pwa`).

## Versions with Security Support

Security fixes are applied and published continuously on the main branch:

| Version / Branch | Receives security fixes |
| :--- | :---: |
| `main` branch (and the active deployment at `cocinametu.es`) | Yes |
| Earlier commits or branches not merged into `main` | No |

## How to Report a Vulnerability Privately

Use only the official channel, **GitHub private vulnerability reporting**:

1. Open the **Security** tab of the repository (`https://github.com/victorZKov/CocinameTu/security`).
2. Click **Report a vulnerability** (`https://github.com/victorZKov/CocinameTu/security/advisories/new`).
3. Submit the private form to open a draft advisory that only the project's maintainers and you can access.

## What to Include in the Report

So that we can reproduce, assess and fix the problem quickly, include as much of the following as possible:

- **Affected component:** the specific crate or package (for example `crates/crypto`, `crates/relay-server`, `crates/wasm-web` or `apps/web-pwa`) and the hash of the commit you reviewed.
- **Steps to reproduce:** a minimal proof of concept, a Rust test or an HTTP request that demonstrates the flaw.
- **Estimated impact:** which security or privacy guarantee is compromised (metadata exposure in the relay, cryptographic validation, web headers, denial of service or storage exhaustion).
- **Proposed mitigation (optional):** if you have already identified the root cause or a possible fix.

## Responsible Disclosure Commitment

- **Do not open public issues, discussions or pull requests** to report security vulnerabilities before the fix is published on `main`.
- We will confirm receipt of the private report through the *GitHub Security Advisories* panel, work with you to validate the patch, and publish the coordinated advisory once the fixed version is deployed.
