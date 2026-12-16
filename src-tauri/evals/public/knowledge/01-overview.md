# Northwind Guard overview

Northwind Guard is an application security platform for engineering teams. It scans source code, open-source dependencies, secrets, infrastructure as code and container images, and shows every finding in one console.

Northwind Guard is a fictional product, written for Apartee's public accuracy test.

## What it scans

- **Code (SAST):** security flaws in your own code.
- **Dependencies (SCA):** known vulnerabilities and licences in open-source packages, with reachability for some languages.
- **Secrets:** API keys, tokens and passwords committed to code, including in the Git history.
- **Infrastructure as code (IaC):** misconfigurations in cloud templates.
- **Containers:** vulnerabilities in container images, in registries and in CI.
- **Repo Posture:** checks the settings of your source-code management system itself (branch protection, admin rights, required reviews).

## How it runs

The Northwind console is a cloud service (SaaS). Scans run on Northwind's cloud workers. Enterprise customers can instead run scans on a self-hosted scanner in their own network.

## Who uses it

Security teams use the console to triage and report. Developers see findings in pull requests and in their IDE (VS Code and JetBrains plugins).
