# Security Policy

## Reporting a vulnerability

Please report security vulnerabilities **privately**. Do not open a public
issue for security problems.

- Use GitHub's "Report a vulnerability" (Security Advisories) on this
  repository, or contact the maintainers listed in `CODEOWNERS`.
- Include a description, affected versions/crates, and reproduction steps.
- We aim to acknowledge reports within a few business days.

## Scope

`buslift` is a passive MIL-STD-1553C monitoring/analysis toolkit. Relevant
classes of issues include:

- Decoder/parser robustness (panics, denial of service on malformed input).
- Incorrect validation that could mislabel non-conformant traffic as valid.
- Offload sinks leaking data to unintended destinations.

## Operational & data-handling security

MIL-STD-1553 traffic from real platforms is frequently classified, proprietary,
or export-controlled (ITAR/EAR). See [`docs/safety.md`](docs/safety.md). Do not
attach captured operational data, logs, or golden vectors derived from real
systems to issues or pull requests.

## Supply chain

We run `cargo deny` and `cargo audit` in CI. Dependency advisories are triaged
as part of normal maintenance.

## Supported versions

The project is pre-1.0; only the latest `main` is supported with security fixes.
