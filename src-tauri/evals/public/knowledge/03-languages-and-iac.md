# Languages and frameworks

## Code scanning (SAST)

Supported languages: Java, Kotlin, JavaScript, TypeScript, Python, Go, C#, Ruby and PHP. Swift is in beta.

C and C++ are not supported. Rust is not supported.

## Dependencies (SCA)

Package managers: Maven, Gradle, npm, Yarn, pnpm, pip, Poetry, Go modules, NuGet, Bundler and Composer.

**Reachability** (whether your code actually calls the vulnerable function) is available for Java, JavaScript, TypeScript and Python only. For other languages, Northwind shows the vulnerability without a reachability verdict.

## Infrastructure as code

Supported: Terraform (HCL and plan files), AWS CloudFormation, Kubernetes manifests and Helm charts.

Azure Bicep, ARM templates and Pulumi are not supported.

## Containers

Northwind scans images built on Debian, Ubuntu, Alpine, Red Hat Enterprise Linux and Amazon Linux, and the language packages inside them. Windows container images are not supported.
