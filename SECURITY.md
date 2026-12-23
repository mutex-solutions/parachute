# Security

Parachute drives real apps on your machine. Please report security problems in private, not in a public issue:
open [Report a vulnerability](https://github.com/mutex-solutions/parachute/security/advisories/new) on GitHub
(or the repository's **Security** tab, then **Report a vulnerability**). Only the maintainers see the report.
No GitHub account? Write to [security@mutex.solutions](mailto:security@mutex.solutions).

Please say which version (`parachute --version`, or the Android app's version), which platform, and the steps to
repeat it. Leave out keys and private text.

## What to expect

1. We confirm that we got your report within 3 business days.
2. We send a first assessment within 10 business days.
3. We fix the problem and agree with you on when to publish the details.

Please give us a reasonable time to release a fix before you publish.

## Supported versions

Only the [latest release](https://github.com/mutex-solutions/parachute/releases/latest) gets security fixes.
Please check that the problem is still there in it. A fix comes as a new release, not as a patch for an older one.

| Version | Security fixes |
|---|---|
| The latest release | Yes |
| Anything older | No, please update |

## What we treat as a security bug

- A risky action (purchase, payment, message, call, deletion, system-changing command) that runs without the user's approval.
- Text from a web page or app that makes the agent act against the user's task (prompt injection) and gets past the policy.
- Password field contents reaching the model or the logs.
