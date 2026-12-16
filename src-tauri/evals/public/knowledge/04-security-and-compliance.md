# Security and compliance

## Certifications

- **SOC 2 Type II**, audited every year. The report is shared under NDA.
- **ISO/IEC 27001** certified.
- An independent penetration test every year; a summary letter is available on request.

## Your source code

- Cloud scans clone the repository into an isolated, single-use worker. The code is deleted when the scan ends, and at the latest one hour after it started.
- Northwind stores findings (file path, line, a snippet of up to 5 lines around the finding) but never a full copy of your code.
- With the self-hosted scanner (Enterprise), code never leaves your network; only findings are sent to the console.

## Data residency

Customer data is hosted in the **United States** (us-east-1) or the **European Union** (Frankfurt, eu-central-1). The region is chosen when the account is created and can't be changed afterwards. EU residency is available on Business and Enterprise.

## Retention

Findings and scan history are kept for as long as the account is active. After an account closes, all data is deleted within 30 days. Audit logs are kept for 1 year.

## Encryption

Data is encrypted in transit with TLS 1.2 or later and at rest with AES-256.

## Single sign-on and user management

- **SSO with SAML 2.0** on Business and Enterprise: tested with Okta, Microsoft Entra ID and Google Workspace.
- **SCIM provisioning** on Enterprise only.
- Multi-factor authentication is available on every plan, and can be required by an admin.
- Roles: Owner, Admin, Security analyst, Developer, Read-only.

## Self-hosted scanner

Enterprise customers can run the scanner in their own network, as a container on Kubernetes or Docker. The scanner needs outbound HTTPS access to the Northwind console. Fully air-gapped installations are not supported, and the console itself is always SaaS.
