# Integrations

## Source-code management (SCM)

| System | Code scanning | Repo Posture |
|---|---|---|
| GitHub (github.com) | Supported | Supported |
| GitHub Enterprise Server 3.10 and later | Supported | Supported |
| GitLab (gitlab.com) | Supported | Supported |
| GitLab Self-Managed 16.0 and later | Supported | Supported |
| Bitbucket Cloud | Supported | Not supported |
| Bitbucket Data Center | Not supported | Not supported |
| Azure DevOps Services (Azure Repos) | Supported | Not supported |
| Azure DevOps Server (on-premise) | Not supported | Not supported |

GitHub Enterprise Server versions before 3.10 are not supported.

## CI/CD

Supported: GitHub Actions, GitLab CI, Jenkins, CircleCI and Azure Pipelines. A CLI (`nw scan`) runs in any other CI system that can run a Linux container.

TeamCity and Bamboo have no native plugin; use the CLI.

## Container registries

Supported: Docker Hub, Amazon ECR, Google Artifact Registry, Azure Container Registry (ACR) and GitHub Container Registry. Red Hat Quay is not supported.

## Ticketing

Supported: Jira Cloud, Jira Data Center and Linear. Northwind creates a ticket per finding or per group of findings, and closes it when the finding is fixed. ServiceNow is not supported.

## Notifications

Slack and Microsoft Teams, per project and per severity.

## SIEM and data export

Findings stream to Splunk (HTTP Event Collector) and Datadog. QRadar is not supported. Every finding is also available through the REST API and a nightly export to Amazon S3.

## IDE

Plugins for VS Code and JetBrains IDEs (IntelliJ IDEA, PyCharm, GoLand, WebStorm, Rider). Visual Studio (not VS Code) is not supported.
