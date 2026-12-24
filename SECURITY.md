# Security Policy

## Supported versions

lichtwerk is in early development and has no versioned releases yet.

| Build | Security support |
| --- | --- |
| Current `main` / `latest` | Best effort |
| Older commits and container images | No backports |

Security fixes are applied to `main`. There is no guaranteed response or patch timeline, and every update may introduce breaking changes. Review changes and back up your installation before updating. See the [deployment guide](docs/deployment.md#backups-and-updates).

## Reporting a vulnerability

Please report suspected security vulnerabilities privately using [GitHub's vulnerability reporting form](https://github.com/lichtwerk-gallery/lichtwerk/security/advisories/new).

Include, where possible:

- The affected commit SHA or container image digest and platform.
- A description of the vulnerability, its impact and prerequisites.
- Steps to reproduce the issue and relevant sanitized logs or a minimal proof of concept.
- Relevant configuration, without passwords, tokens or personal media.

Do not open a public issue or pull request containing vulnerability details. Use [GitHub Issues](https://github.com/lichtwerk-gallery/lichtwerk/issues) for ordinary bugs and feature requests.

Test only installations you own or have explicit permission to test. Avoid accessing, modifying or disclosing other people's data and use disposable fixtures where possible.

## Coordinated disclosure

Reports will be reviewed on a best-effort basis. Please keep vulnerability details private while the issue is investigated and a fix or mitigation is prepared. Coordinate public disclosure through the private report.

## Secure deployment

lichtwerk is intended for use on a trusted private network. The default configuration does not require authentication unless `GALLERY_ADMIN_PASSWORD` is set.

- Do not expose an unauthenticated instance to the internet or an untrusted network.
- Use a strong admin password and keep database credentials private.
- Use HTTPS with `GALLERY_SECURE_COOKIE=true` when deploying behind an HTTPS reverse proxy. Configure `GALLERY_TRUSTED_PROXIES` only for proxies you control.
- Keep original media mounts read-only and use only trusted Lua scan plugins.
- Follow the [deployment guide](docs/deployment.md) for configuration and backups.

