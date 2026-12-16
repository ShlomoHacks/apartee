# Features in detail

## Deduplication

Northwind groups the same issue found by several scanners, or in several branches, into one finding. A finding is the same when it has the same rule, the same file and the same code fingerprint, even if line numbers moved. Security teams triage each issue once.

## Auto-fix pull requests

For dependency vulnerabilities with a fixed version, Northwind opens a pull request that upgrades the package. Auto-fix pull requests are available on GitHub and GitHub Enterprise Server only.

## Custom secret patterns

On Business and Enterprise, admins add their own secret patterns as regular expressions, with a name, a severity and an optional validation step. Common uses are internal API keys and national identity numbers.

## Repo Posture

Repo Posture checks the settings of the source-code management system: branch protection on default branches, required reviews, who has admin rights, outside collaborators, and whether secret scanning push protection is on. It works with GitHub, GitHub Enterprise Server, GitLab and GitLab Self-Managed. Repo Posture is on Business and Enterprise.

## SBOM

Northwind exports a software bill of materials (SBOM) for any project in CycloneDX 1.5 or SPDX 2.3 format, from the console or the API.

## Policies

Admins set policies that fail a pull request check or a CI build, for example "block any new critical finding" or "block secrets". Policies can apply to all projects or to chosen ones.

## Reports

Built-in reports: findings over time, mean time to fix by severity, SLA breaches, and a compliance report mapped to OWASP Top 10 and PCI DSS 4.0.
